use std::net::SocketAddr;

use axum::extract::Extension;
use axum::http::{header::AUTHORIZATION, HeaderName, Method};
use axum::middleware;
use axum::routing::{get, post};
use axum::{Json, Router};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::configuracao::Configuracao;
use crate::gateway::{validar_requisicao, EstadoAplicacao};
use crate::modelos::{IdentidadeAutenticada, RespostaGateway, RespostaSaude};
use crate::{NOME_SERVICO, VERSAO_SERVICO};

pub async fn executar() -> Result<(), String> {
    let configuracao = Configuracao::carregar()?;
    let nivel_log = EnvFilter::try_new(&configuracao.nivel_log)
        .unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::fmt()
        .with_env_filter(nivel_log)
        .with_target(false)
        .compact()
        .init();

    let endereco = configuracao.endereco;
    let tamanho_maximo = configuracao.tamanho_maximo_corpo;
    let origens = configuracao.origens_permitidas.clone();
    let estado = EstadoAplicacao::novo(configuracao);

    let rotas_protegidas = Router::new()
        .route("/api/v1/gateway/verificar", post(verificar_acesso))
        .route_layer(middleware::from_fn_with_state(
            estado.clone(),
            validar_requisicao,
        ))
        .with_state(estado.clone());

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::list(origens))
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([
            AUTHORIZATION,
            HeaderName::from_static("content-type"),
            HeaderName::from_static("x-aplicativo"),
            HeaderName::from_static("x-versao-aplicativo"),
            HeaderName::from_static("x-chave-id"),
            HeaderName::from_static("x-data-assinatura"),
            HeaderName::from_static("x-nonce"),
            HeaderName::from_static("x-assinatura"),
        ])
        .max_age(std::time::Duration::from_secs(600));

    let aplicacao = Router::new()
        .route("/saude", get(consultar_saude))
        .merge(rotas_protegidas)
        .layer(axum::extract::DefaultBodyLimit::max(tamanho_maximo))
        .layer(cors)
        .layer(TraceLayer::new_for_http());

    let ouvinte = tokio::net::TcpListener::bind(endereco)
        .await
        .map_err(|erro| format!("Nao foi possivel abrir {endereco}: {erro}"))?;

    tracing::info!(endereco = %endereco, "Alpha Core iniciado");

    axum::serve(
        ouvinte,
        aplicacao.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(aguardar_encerramento())
    .await
    .map_err(|erro| format!("Falha no servidor HTTP: {erro}"))
}

async fn consultar_saude() -> Json<RespostaSaude> {
    Json(RespostaSaude {
        servico: NOME_SERVICO.to_owned(),
        estado: "operacional".to_owned(),
        versao: VERSAO_SERVICO.to_owned(),
    })
}

async fn verificar_acesso(
    Extension(identidade): Extension<IdentidadeAutenticada>,
) -> Json<RespostaGateway> {
    Json(RespostaGateway {
        autorizado: true,
        sujeito: identidade.sujeito,
        aplicativo: identidade.aplicativo,
        permissoes: identidade.permissoes,
    })
}

async fn aguardar_encerramento() {
    if let Err(erro) = tokio::signal::ctrl_c().await {
        tracing::error!(erro = %erro, "Falha ao aguardar sinal de encerramento");
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use http::HeaderValue;

    #[tokio::test]
    async fn rota_de_saude_informa_versao() {
        let resposta = consultar_saude().await;
        assert_eq!(resposta.0.servico, "alpha-core");
        assert_eq!(resposta.0.estado, "operacional");
        assert!(!resposta.0.versao.is_empty());
    }

    #[test]
    fn endereco_padrao_e_valido() {
        let endereco: SocketAddr = "0.0.0.0:10000".parse().unwrap();
        assert_eq!(endereco.port(), 10000);
    }

    #[test]
    fn origem_https_e_cabecalho_valido() {
        assert!("https://korczaktech.com.br".parse::<HeaderValue>().is_ok());
    }
}
