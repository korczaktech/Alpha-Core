use std::net::{IpAddr, SocketAddr};
use std::time::{Duration, Instant};

use axum::body::{Body, Bytes};
use axum::extract::{ConnectInfo, Extension, Path, State};
use axum::http::{
    HeaderMap, HeaderName, Method, Request, StatusCode,
    header::{AUTHORIZATION, CONTENT_TYPE},
};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::cors::{AllowOrigin, CorsLayer};
use tower_http::trace::TraceLayer;
use tracing_subscriber::EnvFilter;

use crate::armazenamento::{PedidoCommitOmega, ResultadoCommitOmega, ServicoArmazenamento};
use crate::configuracao::Configuracao;
use crate::eventos::{EventoRecebido, LimiteConsulta, NovaInscricao, NovoEvento, ResultadoOperacao, ResultadoPublicacao, ServicoEventos};
use crate::gateway::{EstadoAplicacao, ler_cabecalho, validar_requisicao, versao_permitida};
use crate::identidades::{
    EnvelopeSementePrivada, NovaChavePublica, PerfilFundador, ResumoIdentidadesGovernanca, RevogacaoChave, RevogacaoToken, ServicoIdentidades,
    validar_identificador,
};
use crate::modelos::{DadosToken, IdentidadeAutenticada, RespostaErro, RespostaGateway, RespostaSaude};
use crate::seguranca::{PartesAssinatura, data_dentro_da_validade, montar_conteudo_assinado, validade_nonce, validar_token};
use crate::sincronizacao::{ConsultaDeltas, NovaInscricaoSincronizacao, NovoDelta, ResultadoConsultaDeltas, ResultadoPublicacaoDelta, ServicoSincronizacao};
use crate::telemetria::{RegistroAuditoriaAgregada, ResumoTelemetria, SaudePrivada, ServicoTelemetria};
use crate::{NOME_SERVICO, VERSAO_SERVICO};
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use mongodb::options::ClientOptions;

pub async fn executar() -> Result<(), String> {
    let mut configuracao = Configuracao::carregar()?;
    let nivel_log = EnvFilter::try_new(&configuracao.nivel_log).unwrap_or_else(|_| EnvFilter::new("info"));

    tracing_subscriber::fmt().with_env_filter(nivel_log).with_target(false).compact().init();

    let endereco = configuracao.endereco;
    let mut opcoes_mongodb = ClientOptions::parse(&configuracao.mongodb_uri)
        .await
        .map_err(|erro| format!("URI do MongoDB invalida: {erro}"))?;
    opcoes_mongodb.max_pool_size = Some(10);
    opcoes_mongodb.min_pool_size = Some(0);
    opcoes_mongodb.connect_timeout = Some(Duration::from_secs(10));
    opcoes_mongodb.server_selection_timeout = Some(Duration::from_secs(10));
    opcoes_mongodb.max_idle_time = Some(Duration::from_secs(60));
    let cliente = mongodb::Client::with_options(opcoes_mongodb).map_err(|erro| format!("Falha ao configurar cliente MongoDB: {erro}"))?;
    crate::configuracao_central::carregar_ou_migrar(&cliente, &mut configuracao).await?;
    let armazenamento = ServicoArmazenamento::conectar(&cliente, &configuracao.mongodb_banco).await?;
    let eventos = ServicoEventos::conectar(&cliente, &configuracao.mongodb_banco).await?;
    let sincronizacao = ServicoSincronizacao::conectar(&cliente, &configuracao.mongodb_banco).await?;
    let identidades = ServicoIdentidades::conectar(&cliente, &configuracao).await?;
    let telemetria = ServicoTelemetria::conectar(
        &cliente,
        &configuracao.mongodb_banco,
        configuracao.intervalo_telemetria_segundos,
        configuracao.retencao_telemetria_dias,
    )
    .await?;
    let coletor = telemetria.clone();
    tokio::spawn(async move { coletor.executar().await });
    let aplicacao = construir_aplicacao_com_servicos(
        configuracao,
        Some(eventos),
        Some(sincronizacao),
        Some(telemetria),
        Some(std::sync::Arc::new(identidades)),
        Some(armazenamento),
    );

    let ouvinte = tokio::net::TcpListener::bind(endereco)
        .await
        .map_err(|erro| format!("Nao foi possivel abrir {endereco}: {erro}"))?;

    tracing::info!(endereco = %endereco, "Alpha Core iniciado");

    axum::serve(ouvinte, aplicacao.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(aguardar_encerramento())
        .await
        .map_err(|erro| format!("Falha no servidor HTTP: {erro}"))
}

#[cfg(test)]
fn construir_aplicacao(configuracao: Configuracao) -> Router {
    construir_aplicacao_com_servicos(configuracao, None, None, None, None, None)
}

fn construir_aplicacao_com_servicos(
    configuracao: Configuracao,
    eventos: Option<std::sync::Arc<ServicoEventos>>,
    sincronizacao: Option<std::sync::Arc<ServicoSincronizacao>>,
    telemetria: Option<std::sync::Arc<ServicoTelemetria>>,
    identidades: Option<std::sync::Arc<ServicoIdentidades>>,
    armazenamento: Option<std::sync::Arc<ServicoArmazenamento>>,
) -> Router {
    let tamanho_maximo = configuracao.tamanho_maximo_corpo;
    let origens = configuracao.origens_permitidas.clone();
    let mut estado = match eventos {
        Some(eventos) => EstadoAplicacao::novo(configuracao).com_eventos(eventos),
        None => EstadoAplicacao::novo(configuracao),
    };
    if let Some(sincronizacao) = sincronizacao {
        estado = estado.com_sincronizacao(sincronizacao);
    }
    if let Some(telemetria) = telemetria {
        estado = estado.com_telemetria(telemetria);
    }
    if let Some(identidades) = identidades {
        estado = estado.com_identidades(identidades);
    }
    if let Some(armazenamento) = armazenamento {
        estado = estado.com_armazenamento(armazenamento);
    }

    let estado_publico = estado.clone();
    let rotas_protegidas = Router::new()
        .route("/api/v1/gateway/verificar", post(verificar_acesso))
        .route("/api/v1/gateway/introspect", post(introspectar_token_omega))
        .route("/api/v1/eventos/inscricoes", post(inscrever_eventos))
        .route("/api/v1/eventos", post(publicar_evento))
        .route("/api/v1/eventos/receber", post(receber_eventos))
        .route("/api/v1/eventos/{id}/confirmar", post(confirmar_evento))
        .route("/api/v1/eventos/{id}/falhar", post(registrar_falha_evento))
        .route("/api/v1/sincronizacao/inscricoes", post(inscrever_sincronizacao))
        .route("/api/v1/sincronizacao/deltas", post(publicar_delta))
        .route("/api/v1/armazenamento/commits", post(registrar_commit_omega))
        .route("/api/v1/armazenamento/gc/verify-orphans", post(verificar_orfaos_omega))
        .route("/api/v1/armazenamento/referencias/remover", post(remover_referencia_omega))
        .route("/api/v1/privado/armazenamento/servico/token", post(emitir_token_servico_omega))
        .route("/api/v1/sincronizacao/consultar", post(consultar_deltas))
        .route("/api/v1/telemetria/heartbeat", post(registrar_heartbeat))
        .route("/api/v1/privado/telemetria/resumo", post(consultar_telemetria))
        .route("/api/v1/privado/telemetria/saude", post(consultar_saude_privada))
        .route("/api/v1/privado/telemetria/auditoria", post(consultar_auditoria))
        .route("/api/v1/privado/governanca/configuracao", post(consultar_governanca))
        .route("/api/v1/privado/identidades/chaves/registrar", post(registrar_chave_identidade))
        .route("/api/v1/privado/identidades/semente", post(registrar_semente_fundador))
        .route("/api/v1/privado/identidades/chaves/revogar", post(revogar_chave_identidade))
        .route("/api/v1/privado/identidades/chaves/consultar", post(consultar_chaves_identidade))
        .route("/api/v1/privado/identidades/tokens/revogar", post(revogar_token_identidade))
        .route_layer(middleware::from_fn_with_state(estado.clone(), validar_requisicao))
        .with_state(estado);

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
            HeaderName::from_static("x-versao-assinatura"),
            HeaderName::from_static("x-assinatura"),
            HeaderName::from_static("x-token-recuperacao"),
        ])
        .expose_headers([
            HeaderName::from_static("x-assinatura-servidor"),
            HeaderName::from_static("x-chave-servidor-id"),
            HeaderName::from_static("x-algoritmo-servidor"),
            HeaderName::from_static("x-versao-assinatura-servidor"),
        ])
        .max_age(std::time::Duration::from_secs(600));

    let rotas_identidade = Router::new()
        .route("/api/v1/identidades/perfil-fundador", get(consultar_perfil_fundador))
        .route("/api/v1/identidades/login", post(autenticar_fundador))
        .route("/api/v1/identidades/recuperar-fundador", post(recuperar_acesso_fundador))
        .route_layer(middleware::from_fn_with_state(estado_publico.clone(), proteger_rotas_identidade))
        .with_state(estado_publico.clone());

    let rotas_publicas = Router::new()
        .route("/saude", get(consultar_saude))
        .route("/api/v1/identidades/chave-servidor", get(consultar_chave_publica_servidor))
        .route("/api/v1/identidades/criptografia", get(consultar_perfil_criptografico))
        .with_state(estado_publico);

    Router::new()
        .merge(rotas_publicas)
        .merge(rotas_identidade)
        .merge(rotas_protegidas)
        .layer(axum::extract::DefaultBodyLimit::max(tamanho_maximo))
        .layer(cors)
        .layer(TraceLayer::new_for_http())
}

#[derive(Serialize)]
struct RespostaChavePublicaServidor {
    identificador: String,
    algoritmo: String,
    protocolo: u16,
    chave_publica: String,
}

#[derive(Debug, Deserialize)]
struct PedidoRecuperacaoFundador {
    identificador_chave: String,
    chave_publica: String,
    envelope_semente_privada: EnvelopeSementePrivada,
    sujeito_fundador: Option<String>,
}
#[derive(Debug, Deserialize)]
struct PedidoLoginFundador {
    #[serde(default)]
    sujeito_fundador: Option<String>,
}

#[derive(Debug, Serialize)]
struct RespostaLoginFundador {
    sujeito_fundador: String,
    aplicativo: String,
    versao_aplicativo: String,
    identificador_chave: String,
    jwt_administrativo: String,
    expira_em_unix: u64,
}

#[derive(Debug, Serialize)]
struct AplicativoVersaoGovernanca {
    aplicativo: String,
    versoes: Vec<String>,
}

#[derive(Debug, Serialize)]
struct RespostaGovernanca {
    servico: String,
    versao: String,
    banco_dados: String,
    aplicativo_administrativo: String,
    emissor_token: String,
    audiencia_token: String,
    identificador_chave_servidor: String,
    origens_permitidas: Vec<String>,
    aplicativos: Vec<AplicativoVersaoGovernanca>,
    limite_por_ip: u32,
    limite_por_conta: u32,
    janela_limite_segundos: u64,
    tamanho_maximo_corpo: usize,
    tolerancia_assinatura_segundos: u64,
    aceitar_assinatura_legada: bool,
    confiar_ip_encaminhado: bool,
    intervalo_telemetria_segundos: u64,
    retencao_telemetria_dias: u64,
    algoritmo_jwt: &'static str,
    algoritmo_assinatura: &'static str,
    algoritmo_hash: &'static str,
    armazenamento_segredo_jwt: &'static str,
    armazenamento_sessoes: &'static str,
    armazenamento_nonces: &'static str,
    pqc: &'static str,
    identidades: ResumoIdentidadesGovernanca,
}

async fn proteger_rotas_identidade(State(estado): State<EstadoAplicacao>, requisicao: Request<Body>, proxima: Next) -> Response {
    let inicio = Instant::now();
    let metodo = requisicao.method().as_str().to_owned();
    let caminho = requisicao.uri().path().to_owned();
    let aplicativo = ler_cabecalho(requisicao.headers(), "x-aplicativo").unwrap_or_else(|| "desconhecido".to_owned());
    let versao = ler_cabecalho(requisicao.headers(), "x-versao-aplicativo").unwrap_or_else(|| "nao_permitida".to_owned());
    let ip_encaminhado = if estado.configuracao.confiar_ip_encaminhado {
        requisicao
            .headers()
            .get("cf-connecting-ip")
            .and_then(|valor| valor.to_str().ok())
            .and_then(|valor| valor.trim().parse::<IpAddr>().ok())
    } else {
        None
    };
    let ip = ip_encaminhado
        .or_else(|| {
            requisicao
                .extensions()
                .get::<ConnectInfo<SocketAddr>>()
                .map(|ConnectInfo(endereco)| endereco.ip())
        })
        .map(|endereco| endereco.to_string())
        .unwrap_or_else(|| "origem-desconhecida".to_owned());
    let janela = Duration::from_secs(estado.configuracao.janela_limite_segundos);

    let resposta = if estado.limitador.permitir(format!("ip:{ip}"), estado.configuracao.limite_por_ip, janela).await {
        proxima.run(requisicao).await
    } else {
        resposta_evento(
            StatusCode::TOO_MANY_REQUESTS,
            "limite_por_ip",
            "O limite de requisicoes desta origem foi atingido",
        )
        .into_response()
    };

    if let Some(telemetria) = &estado.telemetria {
        let latencia = u64::try_from(inicio.elapsed().as_micros()).unwrap_or(u64::MAX);
        telemetria.registrar_requisicao(&aplicativo, &versao, &metodo, &caminho, resposta.status().as_u16(), latencia);
    }

    resposta
}

async fn consultar_perfil_fundador(State(estado): State<EstadoAplicacao>) -> Result<Json<PerfilFundador>, (StatusCode, Json<RespostaErro>)> {
    let aplicativo = estado.configuracao.aplicativo_administrativo.clone();
    let versao = estado
        .configuracao
        .versoes_aplicativos
        .get(&aplicativo)
        .and_then(|versoes| versoes.first())
        .cloned()
        .ok_or_else(|| {
            resposta_evento(
                StatusCode::SERVICE_UNAVAILABLE,
                "aplicativo_sem_versao",
                "O aplicativo administrativo nao possui versao cadastrada",
            )
        })?;
    let servico = obter_identidades(&estado)?;
    let perfil = servico
        .consultar_perfil_fundador(&estado.configuracao.url_api_publica, &aplicativo, &versao)
        .await
        .map_err(erro_identidade)?
        .ok_or_else(|| {
            resposta_evento(
                StatusCode::NOT_FOUND,
                "perfil_fundador_nao_encontrado",
                "Nao existe uma chave ativa vinculada a um fundador",
            )
        })?;
    Ok(Json(perfil))
}

async fn autenticar_fundador(
    State(estado): State<EstadoAplicacao>,
    headers: HeaderMap,
    corpo: Bytes,
) -> Result<Json<RespostaLoginFundador>, (StatusCode, Json<RespostaErro>)> {
    let tipo_conteudo = headers
        .get(CONTENT_TYPE)
        .and_then(|valor| valor.to_str().ok())
        .and_then(|valor| valor.split(';').next())
        .map(str::trim);
    if tipo_conteudo.is_none_or(|valor| !valor.eq_ignore_ascii_case("application/json")) {
        return Err(resposta_evento(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "tipo_de_conteudo_invalido",
            "O corpo da requisicao precisa usar application/json",
        ));
    }

    let aplicativo =
        ler_cabecalho(&headers, "x-aplicativo").ok_or_else(|| resposta_evento(StatusCode::BAD_REQUEST, "cabecalho_obrigatorio", "Informe x-aplicativo"))?;
    if aplicativo != estado.configuracao.aplicativo_administrativo {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "aplicativo_nao_autorizado",
            "O login por chave de fundador e restrito ao aplicativo administrativo",
        ));
    }

    let versao = ler_cabecalho(&headers, "x-versao-aplicativo")
        .ok_or_else(|| resposta_evento(StatusCode::BAD_REQUEST, "cabecalho_obrigatorio", "Informe x-versao-aplicativo"))?;
    let versoes_permitidas = estado.configuracao.versoes_aplicativos.get(&aplicativo).ok_or_else(|| {
        resposta_evento(
            StatusCode::FORBIDDEN,
            "aplicativo_nao_reconhecido",
            "O aplicativo nao esta cadastrado no Alpha Core",
        )
    })?;
    if !versao_permitida(versoes_permitidas, &versao) {
        return Err(resposta_evento(
            StatusCode::UPGRADE_REQUIRED,
            "versao_bloqueada",
            "Esta versao do aplicativo nao esta autorizada. Atualize o aplicativo.",
        ));
    }

    let identificador_chave =
        ler_cabecalho(&headers, "x-chave-id").ok_or_else(|| resposta_evento(StatusCode::BAD_REQUEST, "cabecalho_obrigatorio", "Informe x-chave-id"))?;
    validar_identificador(&identificador_chave, "identificador_chave").map_err(erro_identidade)?;

    let data_texto = ler_cabecalho(&headers, "x-data-assinatura")
        .ok_or_else(|| resposta_evento(StatusCode::BAD_REQUEST, "cabecalho_obrigatorio", "Informe x-data-assinatura"))?;
    let data = data_texto.parse::<i64>().map_err(|_| {
        resposta_evento(
            StatusCode::BAD_REQUEST,
            "data_assinatura_invalida",
            "A data da assinatura precisa ser um horario Unix em segundos",
        )
    })?;
    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| {
            resposta_evento(
                StatusCode::INTERNAL_SERVER_ERROR,
                "relogio_indisponivel",
                "Nao foi possivel obter o horario do servidor",
            )
        })?
        .as_secs();
    let agora = i64::try_from(agora).unwrap_or(i64::MAX);
    if !data_dentro_da_validade(data, agora, estado.configuracao.tolerancia_assinatura_segundos) {
        return Err(resposta_evento(
            StatusCode::UNAUTHORIZED,
            "assinatura_fora_da_validade",
            "A assinatura esta fora da janela de tempo permitida",
        ));
    }

    let nonce = ler_cabecalho(&headers, "x-nonce").ok_or_else(|| resposta_evento(StatusCode::BAD_REQUEST, "cabecalho_obrigatorio", "Informe x-nonce"))?;
    if !(16..=128).contains(&nonce.len())
        || !nonce
            .bytes()
            .all(|caractere| caractere.is_ascii_alphanumeric() || caractere == b'-' || caractere == b'_')
    {
        return Err(resposta_evento(
            StatusCode::BAD_REQUEST,
            "nonce_invalido",
            "O identificador unico da requisicao possui formato invalido",
        ));
    }

    let assinatura =
        ler_cabecalho(&headers, "x-assinatura").ok_or_else(|| resposta_evento(StatusCode::BAD_REQUEST, "cabecalho_obrigatorio", "Informe x-assinatura"))?;
    if ler_cabecalho(&headers, "x-versao-assinatura").as_deref() != Some("1") {
        return Err(resposta_evento(
            StatusCode::UPGRADE_REQUIRED,
            "versao_assinatura_incompativel",
            "O login exige o protocolo de assinatura versao 1",
        ));
    }

    let pedido: PedidoLoginFundador =
        serde_json::from_slice(&corpo).map_err(|_| resposta_evento(StatusCode::BAD_REQUEST, "json_invalido", "O corpo precisa ser um objeto JSON valido"))?;
    let sujeito = match pedido.sujeito_fundador.filter(|valor| !valor.trim().is_empty()) {
        Some(sujeito) => sujeito,
        None if estado.configuracao.sujeitos_fundadores.len() == 1 => estado.configuracao.sujeitos_fundadores.iter().next().cloned().unwrap_or_default(),
        None if estado.configuracao.sujeitos_fundadores.is_empty() => "fundador-principal".to_owned(),
        None => {
            return Err(resposta_evento(
                StatusCode::SERVICE_UNAVAILABLE,
                "fundador_ambiguo",
                "Configure exatamente um sujeito fundador para o login sem consulta ao banco",
            ));
        }
    };
    if !estado.configuracao.sujeitos_fundadores.is_empty() && !estado.configuracao.sujeitos_fundadores.contains(&sujeito) {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "fundador_nao_autorizado",
            "O sujeito informado nao esta autorizado como fundador",
        ));
    }

    let partes_assinatura = PartesAssinatura {
        metodo: "POST",
        caminho: "/api/v1/identidades/login",
        aplicativo: &aplicativo,
        versao: &versao,
        identificador_chave: &identificador_chave,
        data: &data_texto,
        nonce: &nonce,
        token: "",
    };
    let conteudo_assinado = montar_conteudo_assinado(partes_assinatura, &corpo);
    crate::seguranca::validar_assinatura(&estado.configuracao, &aplicativo, &identificador_chave, &assinatura, &conteudo_assinado).map_err(|_| {
        resposta_evento(
            StatusCode::UNAUTHORIZED,
            "assinatura_invalida",
            "A assinatura digital da requisicao nao foi aceita",
        )
    })?;

    if !estado
        .limitador
        .permitir(
            format!("chave:{aplicativo}:{identificador_chave}"),
            estado.configuracao.limite_por_conta,
            Duration::from_secs(estado.configuracao.janela_limite_segundos),
        )
        .await
    {
        return Err(resposta_evento(
            StatusCode::TOO_MANY_REQUESTS,
            "limite_por_chave",
            "O limite de autenticacoes desta chave foi atingido",
        ));
    }

    let validade = validade_nonce(estado.configuracao.tolerancia_assinatura_segundos);
    let nonce_novo = estado
        .protetor_repeticao
        .registrar(format!("{aplicativo}:{identificador_chave}:{nonce}"), validade)
        .await;
    if !nonce_novo {
        return Err(resposta_evento(
            StatusCode::CONFLICT,
            "requisicao_repetida",
            "Esta requisicao ja foi recebida anteriormente",
        ));
    }

    let permissoes = vec![
        "gateway:acessar".to_owned(),
        "telemetria:ler".to_owned(),
        "governanca:ler".to_owned(),
        "identidade:gerenciar".to_owned(),
    ];

    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| {
            resposta_evento(
                StatusCode::INTERNAL_SERVER_ERROR,
                "relogio_indisponivel",
                "Nao foi possivel obter o horario do servidor",
            )
        })?
        .as_secs();
    let expiracao = agora.saturating_add(3600);
    let claims = DadosToken {
        sujeito: sujeito.clone(),
        aplicativo: aplicativo.clone(),
        identificador_chave: identificador_chave.clone(),
        permissoes,
        expira_em: expiracao,
        emissor: estado.configuracao.emissor_token.clone(),
        audiencia: estado.configuracao.audiencia_token.clone(),
        plano: Some("fundador".to_owned()),
        identificador_token: Some(uuid::Uuid::new_v4().to_string()),
    };
    let jwt = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(&estado.configuracao.segredo_token),
    )
    .map_err(|_| resposta_evento(StatusCode::INTERNAL_SERVER_ERROR, "falha_emissao_token", "Nao foi possivel emitir o token"))?;

    // Sessao administrativa stateless: a assinatura HS256 e a expiracao do JWT sao a fonte de validade.
    // Nenhuma leitura ou gravacao no MongoDB ocorre durante o login do alpha-admin.

    Ok(Json(RespostaLoginFundador {
        sujeito_fundador: sujeito,
        aplicativo,
        versao_aplicativo: versao,
        identificador_chave,
        jwt_administrativo: jwt,
        expira_em_unix: expiracao,
    }))
}

#[derive(Debug, Serialize)]
struct RespostaRecuperacaoFundador {
    sujeito_fundador: String,
    aplicativo: String,
    versao_aplicativo: String,
    identificador_chave: String,
    jwt_administrativo: String,
    expira_em_unix: u64,
}

async fn recuperar_acesso_fundador(
    State(estado): State<EstadoAplicacao>,
    headers: HeaderMap,
    Json(pedido): Json<PedidoRecuperacaoFundador>,
) -> Result<Json<RespostaRecuperacaoFundador>, (StatusCode, Json<RespostaErro>)> {
    let segredo_recebido = headers.get("x-token-recuperacao").and_then(|v| v.to_str().ok()).unwrap_or_default();
    if segredo_recebido.len() < 32 {
        return Err(resposta_evento(
            StatusCode::UNAUTHORIZED,
            "credencial_recuperacao_invalida",
            "A credencial de recuperacao nao foi aceita",
        ));
    }

    let servico = obter_identidades(&estado)?;
    let fundadores = servico
        .listar_fundadores_ativos(&estado.configuracao.aplicativo_administrativo)
        .await
        .map_err(erro_identidade)?;
    let sujeito = match pedido.sujeito_fundador {
        Some(sujeito) if fundadores.contains(&sujeito) => sujeito,
        Some(_) => {
            return Err(resposta_evento(
                StatusCode::FORBIDDEN,
                "fundador_nao_autorizado",
                "O sujeito informado nao consta no registro de fundadores do MongoDB",
            ));
        }
        None if fundadores.len() == 1 => fundadores[0].clone(),
        None => {
            return Err(resposta_evento(
                StatusCode::BAD_REQUEST,
                "sujeito_obrigatorio",
                "Informe o sujeito fundador quando houver mais de um fundador registrado",
            ));
        }
    };

    let aplicativo = estado.configuracao.aplicativo_administrativo.clone();
    let versao = estado
        .configuracao
        .versoes_aplicativos
        .get(&aplicativo)
        .and_then(|versoes| versoes.first())
        .cloned()
        .ok_or_else(|| {
            resposta_evento(
                StatusCode::SERVICE_UNAVAILABLE,
                "aplicativo_sem_versao",
                "O aplicativo administrativo nao possui versao permitida",
            )
        })?;
    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| {
            resposta_evento(
                StatusCode::INTERNAL_SERVER_ERROR,
                "relogio_indisponivel",
                "Nao foi possivel obter o horario do servidor",
            )
        })?
        .as_secs();
    let expiracao = agora.saturating_add(3600);
    let jti = uuid::Uuid::new_v4().to_string();
    let mut permissoes = servico.permissoes_fundador(&sujeito, &aplicativo).await.map_err(erro_identidade)?;
    if !permissoes.iter().any(|permissao| permissao == "gateway:acessar") {
        permissoes.push("gateway:acessar".to_owned());
    }
    let claims = DadosToken {
        sujeito: sujeito.clone(),
        aplicativo: aplicativo.clone(),
        identificador_chave: pedido.identificador_chave.clone(),
        permissoes,
        expira_em: expiracao,
        emissor: estado.configuracao.emissor_token.clone(),
        audiencia: estado.configuracao.audiencia_token.clone(),
        plano: Some("fundador".to_owned()),
        identificador_token: Some(jti),
    };
    let jwt = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(&estado.configuracao.segredo_token),
    )
    .map_err(|_| resposta_evento(StatusCode::INTERNAL_SERVER_ERROR, "falha_emissao_token", "Nao foi possivel emitir o novo token"))?;

    servico
        .recuperar_chave_fundador(
            &estado.configuracao,
            segredo_recebido,
            &sujeito,
            &jwt,
            &claims,
            crate::identidades::NovaChavePublica {
                aplicativo: aplicativo.clone(),
                identificador: pedido.identificador_chave.clone(),
                sujeito: Some(sujeito.clone()),
                chave_publica: pedido.chave_publica,
                envelope_semente_privada: Some(pedido.envelope_semente_privada),
            },
        )
        .await
        .map_err(erro_identidade)?;

    Ok(Json(RespostaRecuperacaoFundador {
        sujeito_fundador: sujeito,
        aplicativo,
        versao_aplicativo: versao,
        identificador_chave: pedido.identificador_chave,
        jwt_administrativo: jwt,
        expira_em_unix: expiracao,
    }))
}

async fn consultar_perfil_criptografico(State(estado): State<EstadoAplicacao>) -> Json<crate::criptografia::PerfilCriptografico> {
    Json(crate::criptografia::consultar_perfil(
        estado.configuracao.chave_privada_servidor.is_some(),
        estado.configuracao.aceitar_assinatura_legada,
    ))
}

async fn consultar_chave_publica_servidor(
    State(estado): State<EstadoAplicacao>,
) -> Result<Json<RespostaChavePublicaServidor>, (StatusCode, Json<RespostaErro>)> {
    let Some(chave_publica) = crate::seguranca::chave_publica_servidor(&estado.configuracao) else {
        return Err(resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "assinatura_servidor_desabilitada",
            "A assinatura de respostas do servidor ainda nao foi configurada",
        ));
    };
    Ok(Json(RespostaChavePublicaServidor {
        identificador: estado.configuracao.identificador_chave_servidor.clone(),
        algoritmo: "Ed25519".to_owned(),
        protocolo: 1,
        chave_publica,
    }))
}

async fn consultar_saude() -> Json<RespostaSaude> {
    Json(RespostaSaude {
        servico: NOME_SERVICO.to_owned(),
        estado: "operacional".to_owned(),
        versao: VERSAO_SERVICO.to_owned(),
    })
}

async fn verificar_acesso(Extension(identidade): Extension<IdentidadeAutenticada>) -> Json<RespostaGateway> {
    Json(RespostaGateway {
        autorizado: true,
        sujeito: identidade.sujeito,
        aplicativo: identidade.aplicativo,
        permissoes: identidade.permissoes,
    })
}

async fn inscrever_eventos(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<NovaInscricao>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao(&identidade)?;
    let servico = obter_eventos(&estado)?;
    servico.inscrever(&identidade.aplicativo, pedido.tipos).await.map_err(erro_evento)?;
    Ok(Json(ResultadoOperacao { concluido: true }))
}

async fn publicar_evento(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<NovoEvento>,
) -> Result<Json<ResultadoPublicacao>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao(&identidade)?;
    let servico = obter_eventos(&estado)?;
    servico
        .publicar(&identidade.aplicativo, &identidade.sujeito, pedido)
        .await
        .map(Json)
        .map_err(erro_evento)
}

async fn receber_eventos(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(consulta): Json<LimiteConsulta>,
) -> Result<Json<Vec<EventoRecebido>>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao(&identidade)?;
    let servico = obter_eventos(&estado)?;
    servico
        .receber(&identidade.aplicativo, &identidade.sujeito, consulta.limite.unwrap_or(10))
        .await
        .map(Json)
        .map_err(erro_evento)
}

async fn inscrever_sincronizacao(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<NovaInscricaoSincronizacao>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao_sincronizacao(&identidade)?;
    let servico = obter_sincronizacao(&estado)?;
    servico.inscrever(&identidade.aplicativo, pedido.recursos).await.map_err(erro_sincronizacao)?;
    Ok(Json(ResultadoOperacao { concluido: true }))
}

#[derive(Debug, Deserialize)]
struct PedidoTokenServicoOmega {
    identificador_chave: String,
    versao_aplicativo: String,
}

#[derive(Debug, Serialize)]
struct RespostaTokenServicoOmega {
    token: String,
    expira_em: u64,
    aplicativo: String,
    identificador_chave: String,
    identificador_token: String,
    permissoes: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct PedidoIntrospeccaoTokenOmega {
    token: String,
    aplicativo: String,
    versao_aplicativo: String,
    identificador_chave: String,
}

#[derive(Debug, Serialize)]
struct RespostaIntrospeccaoTokenOmega {
    valido: bool,
    sujeito: String,
    aplicativo: String,
    identificador_chave: String,
    permissoes: Vec<String>,
    expira_em: u64,
}

async fn introspectar_token_omega(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<PedidoIntrospeccaoTokenOmega>,
) -> Result<Json<RespostaIntrospeccaoTokenOmega>, (StatusCode, Json<RespostaErro>)> {
    if identidade.aplicativo != "vault"
        || !identidade
            .permissoes
            .iter()
            .any(|permissao| permissao == "omega:auth:validate" || permissao == "admin:*")
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "A identidade nao pode validar tokens de clientes para o Omega",
        ));
    }

    let dados = validar_token(&pedido.token, &estado.configuracao)
        .map_err(|_| resposta_evento(StatusCode::UNAUTHORIZED, "token_invalido", "O token do cliente nao e valido"))?;
    if dados.aplicativo != pedido.aplicativo || dados.identificador_chave != pedido.identificador_chave {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "identidade_nao_corresponde",
            "O token nao corresponde ao aplicativo e a chave informados",
        ));
    }
    let versoes = estado.configuracao.versoes_aplicativos.get(&pedido.aplicativo);
    if !versoes.is_some_and(|valores| versao_permitida(valores, &pedido.versao_aplicativo)) {
        return Err(resposta_evento(
            StatusCode::UPGRADE_REQUIRED,
            "versao_bloqueada",
            "A versao do aplicativo nao esta autorizada",
        ));
    }
    if !estado
        .configuracao
        .chaves_aplicativos
        .get(&pedido.aplicativo)
        .is_some_and(|chaves| chaves.contains_key(&pedido.identificador_chave))
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "chave_nao_cadastrada",
            "A chave publica do aplicativo nao esta cadastrada",
        ));
    }
    if !dados
        .permissoes
        .iter()
        .any(|permissao| permissao == "gateway:acessar" || permissao == "admin:*")
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "O token do cliente nao possui acesso ao gateway",
        ));
    }
    if let Some(identidades) = &estado.identidades {
        if let Some(identificador) = dados.identificador_token.as_deref() {
            match identidades.token_revogado(identificador).await {
                Ok(true) => return Err(resposta_evento(StatusCode::UNAUTHORIZED, "token_revogado", "O token do cliente foi revogado")),
                Ok(false) => {}
                Err(_) => {
                    return Err(resposta_evento(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "cofre_indisponivel",
                        "Nao foi possivel consultar a revogacao do token",
                    ));
                }
            }
        }
    } else {
        return Err(resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "cofre_indisponivel",
            "O registro de identidades nao esta disponivel",
        ));
    }

    Ok(Json(RespostaIntrospeccaoTokenOmega {
        valido: true,
        sujeito: dados.sujeito,
        aplicativo: dados.aplicativo,
        identificador_chave: dados.identificador_chave,
        permissoes: dados.permissoes,
        expira_em: dados.expira_em,
    }))
}

async fn emitir_token_servico_omega(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<PedidoTokenServicoOmega>,
) -> Result<Json<RespostaTokenServicoOmega>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "identidade:gerenciar")?;
    confirmar_fundador_configurado(&estado, &identidade)?;

    let aplicativo = "vault";
    let chave = pedido.identificador_chave.trim();
    let versoes = estado.configuracao.versoes_aplicativos.get(aplicativo);
    if !versoes.is_some_and(|valores| versao_permitida(valores, &pedido.versao_aplicativo)) {
        return Err(resposta_evento(
            StatusCode::UPGRADE_REQUIRED,
            "versao_bloqueada",
            "A versao Vault informada nao esta autorizada no Alpha Core",
        ));
    }
    if !estado
        .configuracao
        .chaves_aplicativos
        .get(aplicativo)
        .is_some_and(|chaves| chaves.contains_key(chave))
    {
        return Err(resposta_evento(
            StatusCode::NOT_FOUND,
            "chave_nao_cadastrada",
            "A chave publica do servico Omega precisa estar cadastrada em configuracao_sistema",
        ));
    }

    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |valor| valor.as_secs());
    let expira_em = agora.saturating_add(30 * 24 * 60 * 60);
    let permissoes = vec![
        "gateway:acessar".to_owned(),
        "omega:commit:all".to_owned(),
        "omega:auth:validate".to_owned(),
        "omega:gc:verify".to_owned(),
        "omega:references:manage".to_owned(),
    ];
    let identificador_token = uuid::Uuid::new_v4().to_string();
    let dados = DadosToken {
        sujeito: "omega-service".to_owned(),
        aplicativo: aplicativo.to_owned(),
        identificador_chave: chave.to_owned(),
        permissoes: permissoes.clone(),
        expira_em,
        emissor: estado.configuracao.emissor_token.clone(),
        audiencia: estado.configuracao.audiencia_token.clone(),
        plano: None,
        identificador_token: Some(identificador_token.clone()),
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &dados,
        &EncodingKey::from_secret(&estado.configuracao.segredo_token),
    )
    .map_err(|_| {
        resposta_evento(
            StatusCode::INTERNAL_SERVER_ERROR,
            "falha_emissao_token",
            "Nao foi possivel emitir o token de servico Omega",
        )
    })?;

    Ok(Json(RespostaTokenServicoOmega {
        token,
        expira_em,
        aplicativo: aplicativo.to_owned(),
        identificador_chave: chave.to_owned(),
        identificador_token,
        permissoes,
    }))
}

#[derive(Debug, Deserialize)]
struct PedidoVerificacaoOrfaosOmega {
    account_id: String,
    cas_ids: Vec<String>,
}

#[derive(Debug, Serialize)]
struct RespostaVerificacaoOrfaosOmega {
    account_id: String,
    referenced_cas_ids: Vec<String>,
}

async fn verificar_orfaos_omega(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<PedidoVerificacaoOrfaosOmega>,
) -> Result<Json<RespostaVerificacaoOrfaosOmega>, (StatusCode, Json<RespostaErro>)> {
    if identidade.aplicativo != "vault"
        || !identidade
            .permissoes
            .iter()
            .any(|permissao| permissao == "omega:gc:verify" || permissao == "admin:*")
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "A identidade nao pode verificar referencias para o GC do Omega",
        ));
    }
    let servico = obter_armazenamento(&estado)?;
    let referenciados = servico.verificar_referencias_lote(&pedido.account_id, &pedido.cas_ids).await.map_err(|erro| {
        if let Some(mensagem) = erro.strip_prefix("entrada:") {
            resposta_evento(StatusCode::BAD_REQUEST, "pedido_gc_invalido", mensagem)
        } else {
            resposta_evento(
                StatusCode::SERVICE_UNAVAILABLE,
                "verificacao_gc_indisponivel",
                "Nao foi possivel consultar as referencias logicas no MongoDB",
            )
        }
    })?;
    Ok(Json(RespostaVerificacaoOrfaosOmega {
        account_id: pedido.account_id,
        referenced_cas_ids: referenciados,
    }))
}

#[derive(Debug, Deserialize)]
struct PedidoRemoverReferenciaOmega {
    account_id: String,
    file_id: String,
}

async fn remover_referencia_omega(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<PedidoRemoverReferenciaOmega>,
) -> Result<Json<serde_json::Value>, (StatusCode, Json<RespostaErro>)> {
    if identidade.aplicativo != "vault"
        || !identidade
            .permissoes
            .iter()
            .any(|permissao| permissao == "omega:references:manage" || permissao == "admin:*")
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "A identidade nao pode remover referencias logicas do Omega",
        ));
    }
    let servico = obter_armazenamento(&estado)?;
    servico.remover_referencia(&pedido.account_id, &pedido.file_id).await.map_err(|erro| {
        if let Some(mensagem) = erro.strip_prefix("entrada:") {
            resposta_evento(StatusCode::BAD_REQUEST, "pedido_referencia_invalido", mensagem)
        } else {
            resposta_evento(
                StatusCode::SERVICE_UNAVAILABLE,
                "referencia_omega_indisponivel",
                "Nao foi possivel remover a referencia logica no MongoDB",
            )
        }
    })?;
    Ok(Json(
        serde_json::json!({"removida":true,"account_id":pedido.account_id,"file_id":pedido.file_id}),
    ))
}

async fn registrar_commit_omega(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<PedidoCommitOmega>,
) -> Result<Json<ResultadoCommitOmega>, (StatusCode, Json<RespostaErro>)> {
    if identidade.aplicativo != "vault"
        || !identidade
            .permissoes
            .iter()
            .any(|permissao| permissao == "omega:commit:all" || permissao == "admin:*")
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "A identidade nao possui permissao para confirmar commits do Omega",
        ));
    }
    let servico = obter_armazenamento(&estado)?;
    servico.confirmar(pedido).await.map(Json).map_err(|erro| {
        if let Some(mensagem) = erro.strip_prefix("entrada:") {
            resposta_evento(StatusCode::BAD_REQUEST, "commit_omega_invalido", mensagem)
        } else if let Some(mensagem) = erro.strip_prefix("conflito:") {
            resposta_evento(StatusCode::CONFLICT, "idempotency_conflict", mensagem)
        } else {
            resposta_evento(
                StatusCode::SERVICE_UNAVAILABLE,
                "falha_commit_omega",
                "Nao foi possivel persistir o commit do Omega",
            )
        }
    })
}

async fn publicar_delta(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<NovoDelta>,
) -> Result<Json<ResultadoPublicacaoDelta>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao_sincronizacao(&identidade)?;
    let servico = obter_sincronizacao(&estado)?;
    servico
        .publicar(&identidade.aplicativo, &identidade.sujeito, pedido)
        .await
        .map(Json)
        .map_err(erro_sincronizacao)
}

async fn consultar_deltas(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(consulta): Json<ConsultaDeltas>,
) -> Result<Json<ResultadoConsultaDeltas>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao_sincronizacao(&identidade)?;
    let servico = obter_sincronizacao(&estado)?;
    servico
        .consultar(&identidade.aplicativo, &identidade.sujeito, consulta)
        .await
        .map(Json)
        .map_err(erro_sincronizacao)
}

#[derive(Debug, Deserialize)]
struct ConsultaTelemetria {
    limite: Option<i64>,
}

#[derive(Debug, Deserialize)]
struct HeartbeatAplicativo {
    estado: Option<String>,
}

async fn registrar_heartbeat(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<HeartbeatAplicativo>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    if !identidade
        .permissoes
        .iter()
        .any(|permissao| permissao == "telemetria:enviar" || permissao == "admin:*")
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "O token nao pode enviar heartbeat",
        ));
    }
    let servico = obter_telemetria(&estado)?;
    servico
        .registrar_heartbeat(&identidade.aplicativo, &identidade.versao, pedido.estado.as_deref().unwrap_or("operacional"))
        .await
        .map_err(erro_telemetria)?;
    Ok(Json(ResultadoOperacao { concluido: true }))
}

async fn registrar_chave_identidade(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<NovaChavePublica>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "identidade:gerenciar")?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_identidades(&estado)?;
    let alvo = format!("{}:{}", pedido.aplicativo, pedido.identificador);
    servico.registrar_chave(&estado.configuracao, pedido).await.map_err(erro_identidade)?;
    if let Err(erro) = servico.registrar_auditoria("chave_registrada", &identidade.sujeito, &alvo).await {
        tracing::error!(erro = %erro, "Falha ao auditar registro de chave");
    }
    Ok(Json(ResultadoOperacao { concluido: true }))
}

async fn registrar_semente_fundador(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(envelope): Json<EnvelopeSementePrivada>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "identidade:gerenciar")?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_identidades(&estado)?;
    let concluido = servico
        .registrar_semente_fundador(&identidade.aplicativo, &identidade.identificador_chave, &identidade.sujeito, &envelope)
        .await
        .map_err(erro_identidade)?;
    if !concluido {
        return Err(resposta_evento(
            StatusCode::NOT_FOUND,
            "chave_nao_encontrada",
            "A chave ativa do fundador nao foi encontrada para salvar a semente",
        ));
    }
    if let Err(erro) = servico
        .registrar_auditoria(
            "semente_privada_cadastrada",
            &identidade.sujeito,
            &format!("{}:{}", identidade.aplicativo, identidade.identificador_chave),
        )
        .await
    {
        tracing::error!(erro = %erro, "Falha ao auditar cadastro da semente privada");
    }
    Ok(Json(ResultadoOperacao { concluido: true }))
}

async fn revogar_chave_identidade(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<RevogacaoChave>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "identidade:gerenciar")?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_identidades(&estado)?;
    let alvo = format!("{}:{}", pedido.aplicativo, pedido.identificador);
    let concluido = servico.revogar_chave(pedido).await.map_err(erro_identidade)?;
    if concluido && let Err(erro) = servico.registrar_auditoria("chave_revogada", &identidade.sujeito, &alvo).await {
        tracing::error!(erro = %erro, "Falha ao auditar revogacao de chave");
    }
    if !concluido {
        return Err(resposta_evento(
            StatusCode::NOT_FOUND,
            "chave_nao_encontrada",
            "A chave nao existe ou ja foi revogada",
        ));
    }
    Ok(Json(ResultadoOperacao { concluido }))
}

#[derive(Debug, Deserialize)]
struct ConsultaChavesIdentidade {
    aplicativo: String,
}

async fn consultar_chaves_identidade(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<ConsultaChavesIdentidade>,
) -> Result<Json<Vec<crate::identidades::ChavePublicaRegistrada>>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "identidade:gerenciar")?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_identidades(&estado)?;
    servico.consultar_chaves(&pedido.aplicativo).await.map(Json).map_err(erro_identidade)
}

async fn revogar_token_identidade(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(pedido): Json<RevogacaoToken>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "identidade:gerenciar")?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_identidades(&estado)?;
    let alvo = pedido.identificador_token.clone();
    servico.revogar_token(pedido).await.map_err(erro_identidade)?;
    if let Err(erro) = servico.registrar_auditoria("token_revogado", &identidade.sujeito, &alvo).await {
        tracing::error!(erro = %erro, "Falha ao auditar revogacao de token");
    }
    Ok(Json(ResultadoOperacao { concluido: true }))
}

fn obter_identidades(estado: &EstadoAplicacao) -> Result<&ServicoIdentidades, (StatusCode, Json<RespostaErro>)> {
    estado.identidades.as_deref().ok_or_else(|| {
        resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "cofre_indisponivel",
            "O Cofre de Identidade nao esta disponivel",
        )
    })
}

fn erro_identidade(erro: String) -> (StatusCode, Json<RespostaErro>) {
    if let Some(mensagem) = erro.strip_prefix("entrada:") {
        return resposta_evento(StatusCode::BAD_REQUEST, "dados_identidade_invalidos", mensagem);
    }
    resposta_evento(
        StatusCode::SERVICE_UNAVAILABLE,
        "falha_no_cofre",
        "Nao foi possivel concluir a operacao de identidade",
    )
}

async fn consultar_telemetria(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(consulta): Json<ConsultaTelemetria>,
) -> Result<Json<Vec<ResumoTelemetria>>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador(&estado, &identidade)?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_telemetria(&estado)?;
    servico
        .consultar_resumos(consulta.limite.unwrap_or(60))
        .await
        .map(Json)
        .map_err(erro_telemetria)
}

async fn consultar_saude_privada(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(_consulta): Json<ConsultaTelemetria>,
) -> Result<Json<SaudePrivada>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador(&estado, &identidade)?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_telemetria(&estado)?;
    servico
        .consultar_saude(VERSAO_SERVICO, &estado.configuracao.versoes_aplicativos)
        .await
        .map(Json)
        .map_err(erro_telemetria)
}

async fn consultar_auditoria(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Json(consulta): Json<ConsultaTelemetria>,
) -> Result<Json<Vec<RegistroAuditoriaAgregada>>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador(&estado, &identidade)?;
    confirmar_fundador_configurado(&estado, &identidade)?;
    let servico = obter_telemetria(&estado)?;
    servico
        .consultar_auditoria(consulta.limite.unwrap_or(60))
        .await
        .map(Json)
        .map_err(erro_telemetria)
}

async fn consultar_governanca(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
) -> Result<Json<RespostaGovernanca>, (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissao(&estado, &identidade, "governanca:ler")?;
    confirmar_fundador_configurado(&estado, &identidade)?;

    let identidades = obter_identidades(&estado)?.resumo_governanca().await.map_err(erro_identidade)?;

    let mut aplicativos: Vec<AplicativoVersaoGovernanca> = estado
        .configuracao
        .versoes_aplicativos
        .iter()
        .map(|(aplicativo, versoes)| {
            let mut versoes = versoes.clone();
            versoes.sort();
            AplicativoVersaoGovernanca {
                aplicativo: aplicativo.clone(),
                versoes,
            }
        })
        .collect();
    aplicativos.sort_by_key(|aplicativo| aplicativo.aplicativo.clone());

    let mut origens_permitidas: Vec<String> = estado
        .configuracao
        .origens_permitidas
        .iter()
        .map(|origem| origem.to_str().unwrap_or_default().to_owned())
        .collect();
    origens_permitidas.sort();

    Ok(Json(RespostaGovernanca {
        servico: NOME_SERVICO.to_owned(),
        versao: VERSAO_SERVICO.to_owned(),
        banco_dados: estado.configuracao.mongodb_banco.clone(),
        aplicativo_administrativo: estado.configuracao.aplicativo_administrativo.clone(),
        emissor_token: estado.configuracao.emissor_token.clone(),
        audiencia_token: estado.configuracao.audiencia_token.clone(),
        identificador_chave_servidor: estado.configuracao.identificador_chave_servidor.clone(),
        origens_permitidas,
        aplicativos,
        limite_por_ip: estado.configuracao.limite_por_ip,
        limite_por_conta: estado.configuracao.limite_por_conta,
        janela_limite_segundos: estado.configuracao.janela_limite_segundos,
        tamanho_maximo_corpo: estado.configuracao.tamanho_maximo_corpo,
        tolerancia_assinatura_segundos: estado.configuracao.tolerancia_assinatura_segundos,
        aceitar_assinatura_legada: estado.configuracao.aceitar_assinatura_legada,
        confiar_ip_encaminhado: estado.configuracao.confiar_ip_encaminhado,
        intervalo_telemetria_segundos: estado.configuracao.intervalo_telemetria_segundos,
        retencao_telemetria_dias: estado.configuracao.retencao_telemetria_dias,
        algoritmo_jwt: "HS256",
        algoritmo_assinatura: "Ed25519 V1",
        algoritmo_hash: "SHA-256",
        armazenamento_segredo_jwt: "ChaCha20-Poly1305 cifrado no MongoDB",
        armazenamento_sessoes: "SHA-256 do JWT, jti, expiracao e estado no MongoDB",
        armazenamento_nonces: "MongoDB com indice TTL",
        pqc: "ML-DSA-65 nao ativo",
        identidades,
    }))
}

fn validar_acesso_fundador(estado: &EstadoAplicacao, identidade: &IdentidadeAutenticada) -> Result<(), (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissoes(estado, identidade, &["telemetria:ler", "governanca:ler"])
}

fn validar_acesso_fundador_com_permissao(
    estado: &EstadoAplicacao,
    identidade: &IdentidadeAutenticada,
    permissao: &str,
) -> Result<(), (StatusCode, Json<RespostaErro>)> {
    validar_acesso_fundador_com_permissoes(estado, identidade, &[permissao])
}

fn validar_acesso_fundador_com_permissoes(
    estado: &EstadoAplicacao,
    identidade: &IdentidadeAutenticada,
    permissoes: &[&str],
) -> Result<(), (StatusCode, Json<RespostaErro>)> {
    let aplicativo_autorizado = identidade.aplicativo == estado.configuracao.aplicativo_administrativo;
    let sujeito_autorizado = estado.configuracao.sujeitos_fundadores.is_empty() || estado.configuracao.sujeitos_fundadores.contains(&identidade.sujeito);
    let permissao_autorizada = identidade
        .permissoes
        .iter()
        .any(|item| item == "admin:*" || permissoes.contains(&item.as_str()));
    if aplicativo_autorizado && sujeito_autorizado && permissao_autorizada {
        Ok(())
    } else {
        Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "acesso_privado_negado",
            "A operacao e restrita ao aplicativo administrativo e a identidades fundadoras com permissao especifica",
        ))
    }
}

fn confirmar_fundador_configurado(estado: &EstadoAplicacao, identidade: &IdentidadeAutenticada) -> Result<(), (StatusCode, Json<RespostaErro>)> {
    // Para o alpha-admin, o vínculo é comprovado pela assinatura Ed25519 validada no login
    // e pelo JWT HS256. A lista local, quando configurada, restringe os sujeitos aceitos.
    if identidade.aplicativo != estado.configuracao.aplicativo_administrativo
        || (!estado.configuracao.sujeitos_fundadores.is_empty() && !estado.configuracao.sujeitos_fundadores.contains(&identidade.sujeito))
    {
        return Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "fundador_nao_autorizado",
            "O sujeito nao esta autorizado para consultar os recursos privados",
        ));
    }
    Ok(())
}

fn obter_telemetria(estado: &EstadoAplicacao) -> Result<&ServicoTelemetria, (StatusCode, Json<RespostaErro>)> {
    estado.telemetria.as_deref().ok_or_else(|| {
        resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "telemetria_indisponivel",
            "O servico de telemetria nao esta disponivel",
        )
    })
}

fn erro_telemetria(erro: String) -> (StatusCode, Json<RespostaErro>) {
    if let Some(mensagem) = erro.strip_prefix("entrada:") {
        return resposta_evento(StatusCode::BAD_REQUEST, "dados_telemetria_invalidos", mensagem);
    }
    resposta_evento(
        StatusCode::SERVICE_UNAVAILABLE,
        "falha_na_telemetria",
        "Nao foi possivel concluir a operacao de telemetria",
    )
}

async fn confirmar_evento(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Path(id): Path<String>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao(&identidade)?;
    let servico = obter_eventos(&estado)?;
    let concluido = servico.confirmar(&identidade.aplicativo, &identidade.sujeito, &id).await.map_err(erro_evento)?;
    if !concluido {
        return Err(resposta_evento(
            StatusCode::NOT_FOUND,
            "evento_nao_encontrado",
            "O evento nao existe ou nao pertence a este aplicativo",
        ));
    }
    Ok(Json(ResultadoOperacao { concluido }))
}

async fn registrar_falha_evento(
    State(estado): State<EstadoAplicacao>,
    Extension(identidade): Extension<IdentidadeAutenticada>,
    Path(id): Path<String>,
) -> Result<Json<ResultadoOperacao>, (StatusCode, Json<RespostaErro>)> {
    validar_permissao(&identidade)?;
    let servico = obter_eventos(&estado)?;
    let concluido = servico.falhar(&identidade.aplicativo, &identidade.sujeito, &id).await.map_err(erro_evento)?;
    if !concluido {
        return Err(resposta_evento(
            StatusCode::NOT_FOUND,
            "evento_nao_encontrado",
            "O evento nao existe ou nao pertence a este aplicativo",
        ));
    }
    Ok(Json(ResultadoOperacao { concluido }))
}

fn obter_eventos(estado: &EstadoAplicacao) -> Result<&ServicoEventos, (StatusCode, Json<RespostaErro>)> {
    estado.eventos.as_deref().ok_or_else(|| {
        resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "eventos_indisponiveis",
            "O barramento de eventos nao esta disponivel",
        )
    })
}

fn obter_armazenamento(estado: &EstadoAplicacao) -> Result<&ServicoArmazenamento, (StatusCode, Json<RespostaErro>)> {
    estado.armazenamento.as_deref().ok_or_else(|| {
        resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "armazenamento_indisponivel",
            "O servico de commits do Omega nao esta disponivel",
        )
    })
}

fn obter_sincronizacao(estado: &EstadoAplicacao) -> Result<&ServicoSincronizacao, (StatusCode, Json<RespostaErro>)> {
    estado.sincronizacao.as_deref().ok_or_else(|| {
        resposta_evento(
            StatusCode::SERVICE_UNAVAILABLE,
            "sincronizacao_indisponivel",
            "O servico Delta Sync nao esta disponivel",
        )
    })
}

fn validar_permissao_sincronizacao(identidade: &IdentidadeAutenticada) -> Result<(), (StatusCode, Json<RespostaErro>)> {
    if identidade
        .permissoes
        .iter()
        .any(|permissao| permissao == "sincronizacao:acessar" || permissao == "admin:*")
    {
        Ok(())
    } else {
        Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "O token nao possui permissao para acessar o Delta Sync",
        ))
    }
}

fn erro_sincronizacao(erro: String) -> (StatusCode, Json<RespostaErro>) {
    if let Some(mensagem) = erro.strip_prefix("entrada:") {
        return resposta_evento(StatusCode::BAD_REQUEST, "dados_sincronizacao_invalidos", mensagem);
    }
    resposta_evento(
        StatusCode::SERVICE_UNAVAILABLE,
        "falha_na_sincronizacao",
        "Nao foi possivel concluir a operacao de sincronizacao",
    )
}

fn validar_permissao(identidade: &IdentidadeAutenticada) -> Result<(), (StatusCode, Json<RespostaErro>)> {
    if identidade
        .permissoes
        .iter()
        .any(|permissao| permissao == "eventos:acessar" || permissao == "admin:*")
    {
        Ok(())
    } else {
        Err(resposta_evento(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "O token nao possui permissao para acessar o barramento de eventos",
        ))
    }
}

fn erro_evento(erro: String) -> (StatusCode, Json<RespostaErro>) {
    let _ = erro;
    resposta_evento(
        StatusCode::SERVICE_UNAVAILABLE,
        "falha_no_barramento",
        "Nao foi possivel concluir a operacao no barramento de eventos",
    )
}

fn resposta_evento(status: StatusCode, codigo: &str, mensagem: &str) -> (StatusCode, Json<RespostaErro>) {
    (
        status,
        Json(RespostaErro {
            codigo: codigo.to_owned(),
            mensagem: mensagem.to_owned(),
        }),
    )
}

async fn aguardar_encerramento() {
    if let Err(erro) = tokio::signal::ctrl_c().await {
        tracing::error!(erro = %erro, "Falha ao aguardar sinal de encerramento");
    }
}

#[cfg(test)]
mod testes {
    use super::*;
    use axum::body::Body;
    use axum::http::{HeaderValue, Request, StatusCode};
    use base64::Engine;
    use base64::engine::general_purpose::STANDARD;
    use ed25519_dalek::{Signer, SigningKey};
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    use std::collections::{HashMap, HashSet};
    use std::time::{SystemTime, UNIX_EPOCH};
    use tower::ServiceExt;

    use crate::modelos::DadosToken;
    use crate::seguranca::{PartesAssinatura, montar_conteudo_assinado};

    fn configuracao_teste() -> (Configuracao, SigningKey) {
        let chave = SigningKey::from_bytes(&[21_u8; 32]);
        let mut chaves = HashMap::new();
        chaves.insert("instalacao-1".to_owned(), chave.verifying_key());

        let mut chaves_aplicativos = HashMap::new();
        chaves_aplicativos.insert("acta".to_owned(), chaves);

        let mut versoes_aplicativos = HashMap::new();
        versoes_aplicativos.insert("acta".to_owned(), vec!["1.0.0".to_owned()]);

        let configuracao = Configuracao {
            mongodb_uri: "mongodb://localhost:27017".to_owned(),
            mongodb_banco: "alpha_core_teste".to_owned(),
            url_api_publica: "https://api.alphacore.korczaktech.com.br".to_owned(),
            endereco: "127.0.0.1:8080".parse().unwrap(),
            nivel_log: "info".to_owned(),
            confiar_ip_encaminhado: false,
            segredo_token: b"segredo-de-teste-com-mais-de-32-bytes".to_vec(),
            emissor_token: "korczaktech".to_owned(),
            audiencia_token: "alpha-core".to_owned(),
            versoes_aplicativos,
            chaves_aplicativos,
            origens_permitidas: Vec::new(),
            limite_por_ip: 100,
            limite_por_conta: 50,
            janela_limite_segundos: 60,
            tamanho_maximo_corpo: 65_536,
            tolerancia_assinatura_segundos: 300,
            aceitar_assinatura_legada: true,
            aplicativo_administrativo: "alpha-admin".to_owned(),
            sujeitos_fundadores: HashSet::from(["fundador-teste".to_owned()]),
            intervalo_telemetria_segundos: 60,
            retencao_telemetria_dias: 90,
            identificador_chave_servidor: "alpha-core-teste".to_owned(),
            chave_privada_servidor: None,
        };

        (configuracao, chave)
    }

    fn criar_requisicao_assinada(chave: &SigningKey, segredo: &[u8]) -> Request<Body> {
        criar_requisicao_assinada_com_nonce(chave, segredo, "identificador-unico-001")
    }

    fn criar_requisicao_assinada_com_nonce(chave: &SigningKey, segredo: &[u8], nonce: &str) -> Request<Body> {
        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let data = agora.to_string();
        let corpo = b"{}".to_vec();
        let dados = DadosToken {
            sujeito: "conta-teste".to_owned(),
            aplicativo: "acta".to_owned(),
            identificador_chave: "instalacao-1".to_owned(),
            permissoes: vec!["gateway:acessar".to_owned()],
            expira_em: agora + 300,
            emissor: "korczaktech".to_owned(),
            audiencia: "alpha-core".to_owned(),
            plano: Some("fundador".to_owned()),
            identificador_token: None,
        };
        let token = encode(&Header::new(Algorithm::HS256), &dados, &EncodingKey::from_secret(segredo)).unwrap();
        let conteudo = montar_conteudo_assinado(
            PartesAssinatura {
                metodo: "POST",
                caminho: "/api/v1/gateway/verificar",
                aplicativo: "acta",
                versao: "1.0.0",
                identificador_chave: "instalacao-1",
                data: &data,
                nonce,
                token: &token,
            },
            &corpo,
        );
        let assinatura = STANDARD.encode(chave.sign(&conteudo).to_bytes());

        Request::builder()
            .method("POST")
            .uri("/api/v1/gateway/verificar")
            .header("authorization", format!("Bearer {token}"))
            .header("x-aplicativo", "acta")
            .header("x-versao-aplicativo", "1.0.0")
            .header("x-versao-assinatura", "1")
            .header("content-type", "application/json")
            .header("x-chave-id", "instalacao-1")
            .header("x-data-assinatura", data)
            .header("x-nonce", nonce)
            .header("x-assinatura", assinatura)
            .body(Body::from(corpo))
            .unwrap()
    }

    #[tokio::test]
    async fn rota_de_saude_informa_versao() {
        let resposta = consultar_saude().await;
        assert_eq!(resposta.0.servico, "alpha-core");
        assert_eq!(resposta.0.estado, "operacional");
        assert!(!resposta.0.versao.is_empty());
    }

    #[tokio::test]
    async fn bloqueia_versao_antiga_com_codigo_426() {
        let (configuracao, _) = configuracao_teste();
        let aplicacao = construir_aplicacao(configuracao);
        let requisicao = Request::builder()
            .method("POST")
            .uri("/api/v1/gateway/verificar")
            .header("x-aplicativo", "acta")
            .header("x-versao-aplicativo", "0.9.0")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();

        let resposta = aplicacao.oneshot(requisicao).await.unwrap();
        assert_eq!(resposta.status(), StatusCode::UPGRADE_REQUIRED);
    }

    #[tokio::test]
    async fn bloqueia_requisicao_sem_token() {
        let (configuracao, _) = configuracao_teste();
        let aplicacao = construir_aplicacao(configuracao);
        let requisicao = Request::builder()
            .method("POST")
            .uri("/api/v1/gateway/verificar")
            .header("x-aplicativo", "acta")
            .header("x-versao-aplicativo", "1.0.0")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();

        let resposta = aplicacao.oneshot(requisicao).await.unwrap();
        assert_eq!(resposta.status(), StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn autoriza_requisicao_assinada_e_bloqueia_repeticao() {
        let (configuracao, chave) = configuracao_teste();
        let segredo = configuracao.segredo_token.clone();
        let aplicacao = construir_aplicacao(configuracao);
        let primeira = criar_requisicao_assinada(&chave, &segredo);
        let segunda = criar_requisicao_assinada_com_nonce(&chave, &segredo, "identificador-unico-001");

        let primeira_resposta = aplicacao.clone().oneshot(primeira).await.unwrap();
        assert_eq!(primeira_resposta.status(), StatusCode::OK);

        let segunda_resposta = aplicacao.oneshot(segunda).await.unwrap();
        assert_eq!(segunda_resposta.status(), StatusCode::CONFLICT);
    }

    #[test]
    fn restringe_telemetria_ao_aplicativo_e_sujeito_fundadores() {
        let (configuracao, _) = configuracao_teste();
        let estado = EstadoAplicacao::novo(configuracao);
        let identidade = IdentidadeAutenticada {
            sujeito: "fundador-teste".to_owned(),
            aplicativo: "alpha-admin".to_owned(),
            versao: "1.0.0".to_owned(),
            identificador_chave: "chave-teste".to_owned(),
            permissoes: vec!["telemetria:ler".to_owned()],
            plano: Some("fundador".to_owned()),
        };
        assert!(validar_acesso_fundador(&estado, &identidade).is_ok());

        let usuario_comum = IdentidadeAutenticada {
            sujeito: "conta-comum".to_owned(),
            aplicativo: "alpha-admin".to_owned(),
            versao: "1.0.0".to_owned(),
            identificador_chave: "chave-teste".to_owned(),
            permissoes: vec!["telemetria:ler".to_owned()],
            plano: None,
        };
        assert!(validar_acesso_fundador(&estado, &usuario_comum).is_err());

        let fundador_sem_permissao = IdentidadeAutenticada {
            sujeito: "fundador-teste".to_owned(),
            aplicativo: "alpha-admin".to_owned(),
            versao: "1.0.0".to_owned(),
            identificador_chave: "chave-teste".to_owned(),
            permissoes: vec!["gateway:acessar".to_owned()],
            plano: None,
        };
        assert!(validar_acesso_fundador(&estado, &fundador_sem_permissao).is_err());

        let app_comum = IdentidadeAutenticada {
            sujeito: "fundador-teste".to_owned(),
            aplicativo: "acta".to_owned(),
            versao: "1.0.0".to_owned(),
            identificador_chave: "chave-teste".to_owned(),
            permissoes: vec!["telemetria:ler".to_owned()],
            plano: None,
        };
        assert!(validar_acesso_fundador(&estado, &app_comum).is_err());
    }

    #[test]
    fn exige_escopo_especifico_para_gerenciar_identidades() {
        let (configuracao, _) = configuracao_teste();
        let estado = EstadoAplicacao::novo(configuracao);
        let administrador = IdentidadeAutenticada {
            sujeito: "fundador-teste".to_owned(),
            aplicativo: "alpha-admin".to_owned(),
            versao: "1.0.0".to_owned(),
            identificador_chave: "chave-teste".to_owned(),
            permissoes: vec!["identidade:gerenciar".to_owned()],
            plano: None,
        };
        assert!(validar_acesso_fundador_com_permissao(&estado, &administrador, "identidade:gerenciar").is_ok());
        assert!(validar_acesso_fundador_com_permissao(&estado, &administrador, "telemetria:ler").is_err());

        let administrador_global = IdentidadeAutenticada {
            permissoes: vec!["admin:*".to_owned()],
            ..administrador.clone()
        };
        assert!(validar_acesso_fundador_com_permissao(&estado, &administrador_global, "identidade:gerenciar").is_ok());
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

    #[allow(clippy::too_many_arguments)]
    fn requisicao_http_omega(
        endereco: SocketAddr,
        metodo: &str,
        caminho: &str,
        corpo: &[u8],
        tipo_conteudo: &str,
        token: &str,
        chave_id: &str,
        chave: &SigningKey,
        chave_idempotencia: Option<&str>,
    ) -> Result<(u16, Vec<u8>), String> {
        use sha2::{Digest, Sha256};
        use std::io::{Read, Write};
        use std::net::TcpStream;

        let data = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|erro| erro.to_string())?
            .as_secs()
            .to_string();
        let nonce = uuid::Uuid::new_v4().to_string();
        let hash_corpo = hex::encode(Sha256::digest(corpo));
        let hash_token = hex::encode(Sha256::digest(token.as_bytes()));
        let canonico = if let Some(idempotency_key) = chave_idempotencia {
            format!("ALPHA-CORE-REQUEST-V2\n{metodo}\n{caminho}\nvault\n0.1.0\n{chave_id}\n{data}\n{nonce}\n{idempotency_key}\n{hash_token}\n{hash_corpo}")
        } else {
            format!("ALPHA-CORE-REQUEST-V1\n{metodo}\n{caminho}\nvault\n0.1.0\n{chave_id}\n{data}\n{nonce}\n{hash_token}\n{hash_corpo}")
        };
        let assinatura = STANDARD.encode(chave.sign(canonico.as_bytes()).to_bytes());
        let versao_assinatura = if chave_idempotencia.is_some() { "2" } else { "1" };
        let mut requisicao = format!(
            "{metodo} {caminho} HTTP/1.1\r\nHost: {endereco}\r\nConnection: close\r\nAuthorization: Bearer {token}\r\nx-aplicativo: vault\r\nx-versao-aplicativo: 0.1.0\r\nx-chave-id: {chave_id}\r\nx-data-assinatura: {data}\r\nx-nonce: {nonce}\r\nx-versao-assinatura: {versao_assinatura}\r\nx-assinatura: {assinatura}\r\ncontent-type: {tipo_conteudo}\r\ncontent-length: {}\r\n",
            corpo.len()
        );
        if let Some(idempotency_key) = chave_idempotencia {
            requisicao.push_str(&format!("idempotency-key: {idempotency_key}\r\n"));
        }
        requisicao.push_str("\r\n");

        let mut stream = TcpStream::connect_timeout(&endereco, Duration::from_secs(5)).map_err(|erro| erro.to_string())?;
        stream.set_read_timeout(Some(Duration::from_secs(20))).map_err(|erro| erro.to_string())?;
        stream
            .write_all(requisicao.as_bytes())
            .and_then(|_| stream.write_all(corpo))
            .map_err(|erro| erro.to_string())?;
        let mut resposta = Vec::new();
        stream.read_to_end(&mut resposta).map_err(|erro| erro.to_string())?;
        let separador = resposta
            .windows(4)
            .position(|janela| janela == b"\r\n\r\n")
            .ok_or_else(|| "Resposta HTTP sem separador de cabecalho".to_owned())?;
        let cabecalho = String::from_utf8_lossy(&resposta[..separador]);
        let status = cabecalho
            .lines()
            .next()
            .and_then(|linha| linha.split_whitespace().nth(1))
            .and_then(|valor| valor.parse::<u16>().ok())
            .ok_or_else(|| "Status HTTP invalido".to_owned())?;
        let corpo_resposta = resposta[separador + 4..].to_vec();
        Ok((status, corpo_resposta))
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    #[ignore = "Executado pela CI com MongoDB e binario Omega reais"]
    async fn omega_end_to_end_real_com_alpha_mongodb_e_remocao_packfile() {
        use crate::armazenamento::ServicoArmazenamento;
        use crate::identidades::ServicoIdentidades;
        use mongodb::Client;
        use std::fs::{self, OpenOptions};
        use std::process::{Command, Stdio};
        use std::time::Duration;

        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let omega_binario = std::env::var("OMEGA_E2E_BINARY").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_e2e_{}", uuid::Uuid::new_v4());
        let (mut configuracao, chave) = configuracao_teste();
        configuracao.mongodb_uri = uri;
        configuracao.mongodb_banco = banco_nome.clone();
        configuracao.versoes_aplicativos.insert("vault".to_owned(), vec!["0.1.0".to_owned()]);
        let chave_cliente = SigningKey::from_bytes(&[42_u8; 32]);
        configuracao.chaves_aplicativos.insert(
            "vault".to_owned(),
            HashMap::from([
                (
                    "37cae30c-d11c-41d2-9d54-18ac270ea6ac".to_owned(),
                    chave.verifying_key(),
                ),
                (
                    "omega-e2e-client-key".to_owned(),
                    chave_cliente.verifying_key(),
                ),
            ]),
        );
        let armazenamento = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let identidades = ServicoIdentidades::conectar(&cliente, &configuracao).await.unwrap();
        let aplicacao = construir_aplicacao_com_servicos(
            configuracao.clone(),
            None,
            None,
            None,
            Some(std::sync::Arc::new(identidades)),
            Some(armazenamento),
        );
        let alpha_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let alpha_endereco = alpha_listener.local_addr().unwrap();
        let alpha_servidor = tokio::spawn(async move {
            axum::serve(alpha_listener, aplicacao).await.unwrap();
        });

        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let dados_token = DadosToken {
            sujeito: "omega-service".to_owned(),
            aplicativo: "vault".to_owned(),
            identificador_chave: "37cae30c-d11c-41d2-9d54-18ac270ea6ac".to_owned(),
            permissoes: vec![
                "gateway:acessar".to_owned(),
                "omega:auth:validate".to_owned(),
                "omega:acessar".to_owned(),
                "omega:gc:run".to_owned(),
                "omega:gc:verify".to_owned(),
                "omega:commit:all".to_owned(),
                "omega:references:manage".to_owned(),
            ],
            expira_em: agora + 900,
            emissor: "korczaktech".to_owned(),
            audiencia: "alpha-core".to_owned(),
            plano: None,
            identificador_token: None,
        };
        let token = encode(
            &Header::new(Algorithm::HS256),
            &dados_token,
            &EncodingKey::from_secret(&configuracao.segredo_token),
        )
        .unwrap();
        let dados_token_cliente = DadosToken {
            sujeito: "conta-omega-e2e".to_owned(),
            aplicativo: "vault".to_owned(),
            identificador_chave: "omega-e2e-client-key".to_owned(),
            permissoes: vec![
                "gateway:acessar".to_owned(),
                "omega:acessar".to_owned(),
            ],
            expira_em: agora + 900,
            emissor: "korczaktech".to_owned(),
            audiencia: "alpha-core".to_owned(),
            plano: None,
            identificador_token: None,
        };
        let token_cliente = encode(
            &Header::new(Algorithm::HS256),
            &dados_token_cliente,
            &EncodingKey::from_secret(&configuracao.segredo_token),
        )
        .unwrap();
        let omega_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let omega_endereco = omega_listener.local_addr().unwrap();
        drop(omega_listener);
        let omega_dados = std::env::temp_dir().join(format!("omega-e2e-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&omega_dados).unwrap();
        let semente = [21_u8; 32];
        let chave_publica = STANDARD.encode(chave.verifying_key().to_bytes());
        let chave_publica_cliente = STANDARD.encode(chave_cliente.verifying_key().to_bytes());
        let chaves_publicas = serde_json::json!({
            "vault": { "omega-e2e-client-key": chave_publica_cliente }
        });
        let mut omega = Command::new(omega_binario)
            .env("ALPHA_CORE_COMMIT_URL", format!("http://{alpha_endereco}/api/v1/armazenamento/commits"))
            .env("ALPHA_CORE_INTROSPECTION_URL", format!("http://{alpha_endereco}/api/v1/gateway/introspect"))
            .env(
                "ALPHA_CORE_GC_VERIFY_URL",
                format!("http://{alpha_endereco}/api/v1/armazenamento/gc/verify-orphans"),
            )
            .env("ALPHA_CORE_TOKEN", &token)
            .env("ALPHA_CORE_APPLICATION", "vault")
            .env("ALPHA_CORE_VERSION", "0.1.0")
            .env("ALPHA_CORE_KEY_ID", "37cae30c-d11c-41d2-9d54-18ac270ea6ac")
            .env("ALPHA_CORE_SIGNING_SEED_BASE64", STANDARD.encode(semente))
            .env("OMEGA_E2E_PUBLIC_KEY_BASE64", &chave_publica)
            .env("OMEGA_E2E_PUBLIC_KEYS_JSON", chaves_publicas.to_string())
            .env("OMEGA_UPLOAD_LEASE_TTL_SECS", "30")
            .env("OMEGA_BIND", omega_endereco.to_string())
            .env("OMEGA_DATA_DIR", &omega_dados)
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap();

        let mut omega_pronto = false;
        for _ in 0..100 {
            if let Ok((status, _)) = requisicao_http_omega(
                omega_endereco,
                "GET",
                "/health",
                b"",
                "application/json",
                &token_cliente,
                "omega-e2e-client-key",
                &chave_cliente,
                None,
            ) && status == 200
            {
                omega_pronto = true;
                break;
            }
            if omega.try_wait().unwrap().is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(omega_pronto, "Servidor Omega real nao iniciou");

        let cas = [0xa5_u8; 32];
        let mut payload = vec![1_u8];
        payload.extend_from_slice(&cas);
        payload.extend_from_slice(&[0_u8; 28]);
        let cas_hex = hex::encode(cas);
        let (upload_status, upload_body) = requisicao_http_omega(
            omega_endereco,
            "PUT",
            &format!("/api/v1/chunks/{cas_hex}"),
            &payload,
            "application/octet-stream",
            &token_cliente,
            "omega-e2e-client-key",
            &chave_cliente,
            None,
        )
        .unwrap();
        assert_eq!(upload_status, 201, "{}", String::from_utf8_lossy(&upload_body));
        let upload_json: serde_json::Value = serde_json::from_slice(&upload_body).unwrap();
        let lease_id = upload_json["lease_id"].as_str().unwrap().to_owned();
        let lease_expira_em = upload_json["lease_expires_at_unix"].as_u64().unwrap();

        let idempotency_key = "omega-e2e-commit-00000001";
        let manifesto = serde_json::json!({
            "manifest": {
                "file_id": "arquivo-omega-e2e",
                "file_name": "e2e.bin",
                "content_type": "application/octet-stream",
                "size": 12,
                "chunks": [{ "cas_id": cas_hex, "offset": 0, "length": 12 }]
            }
        });
        let corpo_commit = serde_json::to_vec(&manifesto).unwrap();
        let (commit_status, commit_body) = requisicao_http_omega(
            omega_endereco,
            "POST",
            "/api/v1/manifests/commit",
            &corpo_commit,
            "application/json",
            &token_cliente,
            "omega-e2e-client-key",
            &chave_cliente,
            Some(idempotency_key),
        )
        .unwrap();
        assert_eq!(commit_status, 201, "{}", String::from_utf8_lossy(&commit_body));

        let banco = cliente.database(&banco_nome);
        let commits = banco.collection::<mongodb::bson::Document>("commits_omega");
        let mut callback_confirmado = false;
        for _ in 0..100 {
            if commits
                .find_one(mongodb::bson::doc! {
                    "account_id": "conta-omega-e2e",
                    "idempotency_key": idempotency_key
                })
                .await
                .unwrap()
                .is_some()
            {
                callback_confirmado = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(callback_confirmado, "Callback real nao persistiu commit no MongoDB");
        let diretorio_commits = omega_dados.join("commits");
        let mut callback_entregue = false;
        for _ in 0..100 {
            for entrada in fs::read_dir(&diretorio_commits).unwrap().filter_map(Result::ok) {
                let caminho = entrada.path();
                if caminho.extension().and_then(|valor| valor.to_str()) != Some("json") {
                    continue;
                }
                let documento: serde_json::Value = serde_json::from_slice(&fs::read(caminho).unwrap()).unwrap();
                if documento["idempotency_key"] == idempotency_key && documento["callback_delivered"].as_bool() == Some(true) {
                    callback_entregue = true;
                    break;
                }
            }
            if callback_entregue {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
        assert!(callback_entregue, "Omega nao confirmou a entrega do callback");

        let referencia = serde_json::to_vec(&serde_json::json!({
            "account_id": "conta-omega-e2e",
            "file_id": "arquivo-omega-e2e"
        }))
        .unwrap();
        let (remocao_status, remocao_body) = requisicao_http_omega(
            alpha_endereco,
            "POST",
            "/api/v1/armazenamento/referencias/remover",
            &referencia,
            "application/json",
            &token_cliente,
            "omega-e2e-client-key",
            &chave_cliente,
            None,
        )
        .unwrap();
        assert_eq!(remocao_status, 200, "{}", String::from_utf8_lossy(&remocao_body));

        tokio::time::sleep(Duration::from_secs(31)).await;
        let agora_gc = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        assert!(lease_expira_em <= agora_gc, "Lease transitória ainda não expirou");
        let diretorio_packs = omega_dados.join("storage/packs");
        let pack_path = fs::read_dir(&diretorio_packs)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entrada| entrada.path())
            .find(|caminho| caminho.extension().and_then(|valor| valor.to_str()) == Some("pack"))
            .expect("Packfile do upload nao encontrado");
        let pack = OpenOptions::new().write(true).open(&pack_path).unwrap();
        pack.set_times(std::fs::FileTimes::new().set_modified(std::time::UNIX_EPOCH)).unwrap();

        let gc_body = serde_json::to_vec(&serde_json::json!({ "minimum_age_seconds": 3600 })).unwrap();
        let (gc_status, gc_resposta) = requisicao_http_omega(
            omega_endereco,
            "POST",
            "/api/v1/gc/run",
            &gc_body,
            "application/json",
            &token_cliente,
            "omega-e2e-client-key",
            &chave_cliente,
            None,
        )
        .unwrap();
        assert_eq!(gc_status, 200, "{}", String::from_utf8_lossy(&gc_resposta));
        assert!(!pack_path.exists(), "GC nao removeu fisicamente o packfile");
        assert!(
            !omega_dados.join("leases").join(format!("{lease_id}.json")).exists(),
            "Lease expirada permaneceu persistida apos o ciclo de GC"
        );

        omega.kill().unwrap();
        omega.wait().unwrap();
        alpha_servidor.abort();
        cliente.database(&banco_nome).drop().await.unwrap();
        fs::remove_dir_all(&omega_dados).unwrap();
    }

    #[tokio::test]
    #[ignore = "Executado pela CI com MongoDB descartavel"]
    async fn callback_omega_real_valida_assinatura_autorizacao_e_persiste_idempotencia() {
        use crate::armazenamento::{ServicoArmazenamento, serializar_manifesto_canonico};
        use axum::body::to_bytes;
        use mongodb::Client;
        use serde_json::{Value, json};
        use std::time::{SystemTime, UNIX_EPOCH};

        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_http_{}", uuid::Uuid::new_v4());
        let armazenamento = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();

        let (mut configuracao, chave) = configuracao_teste();
        let segredo = configuracao.segredo_token.clone();
        configuracao.versoes_aplicativos.insert("vault".to_owned(), vec!["1.0.0".to_owned()]);
        configuracao
            .chaves_aplicativos
            .insert("vault".to_owned(), HashMap::from([("omega-http-test-key".to_owned(), chave.verifying_key())]));
        let aplicacao = construir_aplicacao_com_servicos(configuracao, None, None, None, None, Some(armazenamento));

        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let token_dados = DadosToken {
            sujeito: "omega-service".to_owned(),
            aplicativo: "vault".to_owned(),
            identificador_chave: "omega-http-test-key".to_owned(),
            permissoes: vec![
                "gateway:acessar".to_owned(),
                "omega:commit:all".to_owned(),
                "omega:gc:verify".to_owned(),
                "omega:references:manage".to_owned(),
            ],
            expira_em: agora + 300,
            emissor: "korczaktech".to_owned(),
            audiencia: "alpha-core".to_owned(),
            plano: None,
            identificador_token: None,
        };
        let token = encode(&Header::new(Algorithm::HS256), &token_dados, &EncodingKey::from_secret(&segredo)).unwrap();

        let chave_idempotencia = "omega-http-idempotencia-0001";
        let criar_requisicao = |nonce: &str, manifest: Value| {
            let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
            let corpo = serde_json::to_vec(&json!({
                "account_id": "conta-http-integracao",
                "idempotency_key": chave_idempotencia,
                "manifest": manifest,
                "manifest_hash": manifest_hash,
                "created_at_unix": agora
            }))
            .unwrap();
            let data = agora.to_string();
            let conteudo = montar_conteudo_assinado(
                PartesAssinatura {
                    metodo: "POST",
                    caminho: "/api/v1/armazenamento/commits",
                    aplicativo: "vault",
                    versao: "1.0.0",
                    identificador_chave: "omega-http-test-key",
                    data: &data,
                    nonce,
                    token: &token,
                },
                &corpo,
            );
            let assinatura = STANDARD.encode(chave.sign(&conteudo).to_bytes());
            Request::builder()
                .method("POST")
                .uri("/api/v1/armazenamento/commits")
                .header("authorization", format!("Bearer {token}"))
                .header("x-aplicativo", "vault")
                .header("x-versao-aplicativo", "1.0.0")
                .header("x-chave-id", "omega-http-test-key")
                .header("x-data-assinatura", data)
                .header("x-nonce", nonce)
                .header("x-versao-assinatura", "1")
                .header("x-assinatura", assinatura)
                .header("content-type", "application/json")
                .body(Body::from(corpo))
                .unwrap()
        };

        let criar_requisicao_gc = |nonce: &str| {
            let corpo = serde_json::to_vec(&json!({
                "account_id": "conta-http-integracao",
                "cas_ids": ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"]
            }))
            .unwrap();
            let data = agora.to_string();
            let caminho = "/api/v1/armazenamento/gc/verify-orphans";
            let conteudo = montar_conteudo_assinado(
                PartesAssinatura {
                    metodo: "POST",
                    caminho,
                    aplicativo: "vault",
                    versao: "1.0.0",
                    identificador_chave: "omega-http-test-key",
                    data: &data,
                    nonce,
                    token: &token,
                },
                &corpo,
            );
            let assinatura = STANDARD.encode(chave.sign(&conteudo).to_bytes());
            Request::builder()
                .method("POST")
                .uri(caminho)
                .header("authorization", format!("Bearer {token}"))
                .header("x-aplicativo", "vault")
                .header("x-versao-aplicativo", "1.0.0")
                .header("x-chave-id", "omega-http-test-key")
                .header("x-data-assinatura", data)
                .header("x-nonce", nonce)
                .header("x-versao-assinatura", "1")
                .header("x-assinatura", assinatura)
                .header("content-type", "application/json")
                .body(Body::from(corpo))
                .unwrap()
        };

        let criar_requisicao_remocao = |nonce: &str| {
            let corpo = serde_json::to_vec(&json!({
                "account_id": "conta-http-integracao",
                "file_id": "arquivo-http-integracao"
            }))
            .unwrap();
            let data = agora.to_string();
            let caminho = "/api/v1/armazenamento/referencias/remover";
            let conteudo = montar_conteudo_assinado(
                PartesAssinatura {
                    metodo: "POST",
                    caminho,
                    aplicativo: "vault",
                    versao: "1.0.0",
                    identificador_chave: "omega-http-test-key",
                    data: &data,
                    nonce,
                    token: &token,
                },
                &corpo,
            );
            let assinatura = STANDARD.encode(chave.sign(&conteudo).to_bytes());
            Request::builder()
                .method("POST")
                .uri(caminho)
                .header("authorization", format!("Bearer {token}"))
                .header("x-aplicativo", "vault")
                .header("x-versao-aplicativo", "1.0.0")
                .header("x-chave-id", "omega-http-test-key")
                .header("x-data-assinatura", data)
                .header("x-nonce", nonce)
                .header("x-versao-assinatura", "1")
                .header("x-assinatura", assinatura)
                .header("content-type", "application/json")
                .body(Body::from(corpo))
                .unwrap()
        };

        let manifesto = json!({
            "file_id": "arquivo-http-integracao",
            "file_name": "integracao.bin",
            "content_type": "application/octet-stream",
            "size": 1,
            "chunks": [{
                "cas_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "offset": 0,
                "length": 1
            }]
        });
        let primeira = aplicacao
            .clone()
            .oneshot(criar_requisicao("omega-http-nonce-00000001", manifesto.clone()))
            .await
            .unwrap();
        let primeira_status = primeira.status();
        let primeira_body = to_bytes(primeira.into_body(), 64 * 1024).await.unwrap();
        assert_eq!(
            primeira_status,
            StatusCode::OK,
            "resposta do callback Omega: {}",
            String::from_utf8_lossy(&primeira_body)
        );
        let primeira_json: Value = serde_json::from_slice(&primeira_body).unwrap();
        assert_eq!(primeira_json["confirmado"], true);
        assert_eq!(primeira_json["repetido"], false);

        let verificacao_gc = aplicacao.clone().oneshot(criar_requisicao_gc("omega-gc-http-nonce-000001")).await.unwrap();
        assert_eq!(verificacao_gc.status(), StatusCode::OK);
        let verificacao_body = to_bytes(verificacao_gc.into_body(), 64 * 1024).await.unwrap();
        let verificacao_json: Value = serde_json::from_slice(&verificacao_body).unwrap();
        assert_eq!(verificacao_json["account_id"], "conta-http-integracao");
        assert_eq!(
            verificacao_json["referenced_cas_ids"],
            json!(["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"])
        );

        let remocao = aplicacao.clone().oneshot(criar_requisicao_remocao("omega-gc-remove-nonce-0001")).await.unwrap();
        assert_eq!(remocao.status(), StatusCode::OK);
        let remocao_body = to_bytes(remocao.into_body(), 64 * 1024).await.unwrap();
        let remocao_json: Value = serde_json::from_slice(&remocao_body).unwrap();
        assert_eq!(remocao_json["removida"], true);

        let verificacao_apos_remocao = aplicacao.clone().oneshot(criar_requisicao_gc("omega-gc-http-nonce-000002")).await.unwrap();
        assert_eq!(verificacao_apos_remocao.status(), StatusCode::OK);
        let verificacao_apos_remocao_body = to_bytes(verificacao_apos_remocao.into_body(), 64 * 1024).await.unwrap();
        let verificacao_apos_remocao_json: Value = serde_json::from_slice(&verificacao_apos_remocao_body).unwrap();
        assert_eq!(verificacao_apos_remocao_json["referenced_cas_ids"].as_array().unwrap().len(), 0);

        let repetida = aplicacao
            .clone()
            .oneshot(criar_requisicao("omega-http-nonce-00000002", manifesto.clone()))
            .await
            .unwrap();
        assert_eq!(repetida.status(), StatusCode::OK);
        let repetida_body = to_bytes(repetida.into_body(), 64 * 1024).await.unwrap();
        let repetida_json: Value = serde_json::from_slice(&repetida_body).unwrap();
        assert_eq!(repetida_json["repetido"], true);

        let manifesto_conflitante = json!({
            "file_id": "arquivo-diferente",
            "file_name": "integracao.bin",
            "content_type": "application/octet-stream",
            "size": 0,
            "chunks": []
        });
        let conflito = aplicacao
            .oneshot(criar_requisicao("omega-http-nonce-00000003", manifesto_conflitante))
            .await
            .unwrap();
        assert_eq!(conflito.status(), StatusCode::CONFLICT);

        cliente.database(&banco_nome).drop().await.unwrap();
    }
}
