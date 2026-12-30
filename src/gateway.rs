use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Json;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, State};
use axum::http::{
    HeaderMap, HeaderValue, Request, StatusCode,
    header::{AUTHORIZATION, CONTENT_TYPE},
};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};

use crate::armazenamento::ServicoArmazenamento;
use crate::configuracao::Configuracao;
use crate::eventos::ServicoEventos;
use crate::identidades::ServicoIdentidades;
use crate::limites::{Limitador, ProtetorRepeticao};
use crate::modelos::{IdentidadeAutenticada, RespostaErro};
use crate::seguranca::{
    PartesAssinatura, assinar_resposta, data_dentro_da_validade, montar_conteudo_assinado, montar_conteudo_assinado_legado, validade_nonce, validar_assinatura,
    validar_token,
};
use crate::sincronizacao::ServicoSincronizacao;
use crate::telemetria::ServicoTelemetria;

#[derive(Clone)]
pub struct EstadoAplicacao {
    pub configuracao: Arc<Configuracao>,
    pub limitador: Arc<Limitador>,
    pub protetor_repeticao: Arc<ProtetorRepeticao>,
    pub armazenamento: Option<Arc<ServicoArmazenamento>>,
    pub eventos: Option<Arc<ServicoEventos>>,
    pub sincronizacao: Option<Arc<ServicoSincronizacao>>,
    pub telemetria: Option<Arc<ServicoTelemetria>>,
    pub identidades: Option<Arc<ServicoIdentidades>>,
}

impl EstadoAplicacao {
    pub fn novo(configuracao: Configuracao) -> Self {
        Self {
            configuracao: Arc::new(configuracao),
            limitador: Arc::new(Limitador::novo()),
            protetor_repeticao: Arc::new(ProtetorRepeticao::novo()),
            armazenamento: None,
            eventos: None,
            sincronizacao: None,
            telemetria: None,
            identidades: None,
        }
    }

    pub fn com_armazenamento(mut self, armazenamento: Arc<ServicoArmazenamento>) -> Self {
        self.armazenamento = Some(armazenamento);
        self
    }

    pub fn com_eventos(mut self, eventos: Arc<ServicoEventos>) -> Self {
        self.eventos = Some(eventos);
        self
    }

    pub fn com_sincronizacao(mut self, sincronizacao: Arc<ServicoSincronizacao>) -> Self {
        self.sincronizacao = Some(sincronizacao);
        self
    }

    pub fn com_telemetria(mut self, telemetria: Arc<ServicoTelemetria>) -> Self {
        self.telemetria = Some(telemetria);
        self
    }

    pub fn com_identidades(mut self, identidades: Arc<ServicoIdentidades>) -> Self {
        self.identidades = Some(identidades);
        self
    }
}

pub async fn validar_requisicao(State(estado): State<EstadoAplicacao>, requisicao: Request<Body>, proxima: Next) -> Response {
    let metodo = requisicao.method().as_str().to_owned();
    let caminho = requisicao
        .uri()
        .path_and_query()
        .map(|valor| valor.as_str())
        .unwrap_or(requisicao.uri().path())
        .to_owned();
    let nonce_resposta = ler_cabecalho(requisicao.headers(), "x-nonce").unwrap_or_default();
    let aplicativo_informado = ler_cabecalho(requisicao.headers(), "x-aplicativo").unwrap_or_default();
    let versao_informada = ler_cabecalho(requisicao.headers(), "x-versao-aplicativo").unwrap_or_default();
    let (aplicativo, versao) = match estado.configuracao.versoes_aplicativos.get(&aplicativo_informado) {
        Some(versoes) => (
            aplicativo_informado,
            if versoes.iter().any(|permitida| permitida == &versao_informada) {
                versao_informada
            } else {
                "nao_permitida".to_owned()
            },
        ),
        None => ("desconhecido".to_owned(), "nao_permitida".to_owned()),
    };
    let inicio = Instant::now();
    let resposta = validar_requisicao_interna(State(estado.clone()), requisicao, proxima).await;
    let resposta = if estado.configuracao.chave_privada_servidor.is_some() {
        assinar_resposta_http(&estado, &metodo, &caminho, &nonce_resposta, resposta).await
    } else {
        resposta
    };
    if let Some(telemetria) = &estado.telemetria {
        let latencia = inicio.elapsed().as_micros().min(u128::from(u64::MAX)) as u64;
        telemetria.registrar_requisicao(&aplicativo, &versao, &metodo, &caminho, resposta.status().as_u16(), latencia);
    }
    resposta
}

async fn assinar_resposta_http(estado: &EstadoAplicacao, metodo: &str, caminho: &str, nonce: &str, resposta: Response) -> Response {
    let (mut partes, corpo) = resposta.into_parts();
    let bytes = match to_bytes(corpo, 8 * 1024 * 1024).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return resposta_erro(
                StatusCode::INTERNAL_SERVER_ERROR,
                "resposta_muito_grande",
                "A resposta ultrapassou o limite de assinatura",
            );
        }
    };
    let Some(assinatura) = assinar_resposta(&estado.configuracao, metodo, caminho, partes.status.as_u16(), nonce, &bytes) else {
        return Response::from_parts(partes, Body::from(bytes));
    };
    let Ok(assinatura) = HeaderValue::from_str(&assinatura) else {
        return resposta_erro(
            StatusCode::INTERNAL_SERVER_ERROR,
            "falha_assinatura_servidor",
            "Nao foi possivel assinar a resposta",
        );
    };
    partes.headers.insert("x-assinatura-servidor", assinatura);
    partes.headers.insert(
        "x-chave-servidor-id",
        HeaderValue::from_str(&estado.configuracao.identificador_chave_servidor).unwrap_or_else(|_| HeaderValue::from_static("alpha-core")),
    );
    partes.headers.insert("x-algoritmo-servidor", HeaderValue::from_static("Ed25519"));
    partes.headers.insert("x-versao-assinatura-servidor", HeaderValue::from_static("1"));
    Response::from_parts(partes, Body::from(bytes))
}

async fn validar_requisicao_interna(State(estado): State<EstadoAplicacao>, requisicao: Request<Body>, proxima: Next) -> Response {
    let (mut partes, corpo) = requisicao.into_parts();
    let tamanho_maximo = estado.configuracao.tamanho_maximo_corpo;

    let bytes_corpo = match to_bytes(corpo, tamanho_maximo).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return resposta_erro(
                StatusCode::PAYLOAD_TOO_LARGE,
                "corpo_muito_grande",
                "O corpo da requisicao ultrapassa o limite permitido",
            );
        }
    };

    let endereco_ip_encaminhado = if estado.configuracao.confiar_ip_encaminhado {
        partes
            .headers
            .get("cf-connecting-ip")
            .and_then(|valor| valor.to_str().ok())
            .and_then(|valor| valor.trim().parse::<IpAddr>().ok())
    } else {
        None
    };

    let endereco_ip = endereco_ip_encaminhado
        .or_else(|| partes.extensions.get::<ConnectInfo<SocketAddr>>().map(|ConnectInfo(endereco)| endereco.ip()))
        .map(|endereco| endereco.to_string())
        .unwrap_or_else(|| "origem-desconhecida".to_owned());

    let janela = Duration::from_secs(estado.configuracao.janela_limite_segundos);
    if !estado
        .limitador
        .permitir(format!("ip:{endereco_ip}"), estado.configuracao.limite_por_ip, janela)
        .await
    {
        return resposta_erro(
            StatusCode::TOO_MANY_REQUESTS,
            "limite_por_ip",
            "O limite de requisicoes desta origem foi atingido",
        );
    }

    let tipo_conteudo = partes
        .headers
        .get(CONTENT_TYPE)
        .and_then(|valor| valor.to_str().ok())
        .and_then(|valor| valor.split(';').next())
        .map(str::trim);

    if tipo_conteudo.is_none_or(|valor| !valor.eq_ignore_ascii_case("application/json")) {
        return resposta_erro(
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            "tipo_de_conteudo_invalido",
            "O corpo da requisicao precisa usar application/json",
        );
    }

    let documento = serde_json::from_slice::<serde_json::Value>(&bytes_corpo);
    if !documento.is_ok_and(|valor| valor.is_object()) {
        return resposta_erro(
            StatusCode::BAD_REQUEST,
            "json_invalido",
            "O corpo da requisicao precisa ser um objeto JSON valido",
        );
    }

    let aplicativo = match ler_cabecalho(&partes.headers, "x-aplicativo") {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "cabecalho_obrigatorio",
                "A requisicao nao possui todos os cabecalhos obrigatorios",
            );
        }
    };

    let versao = match ler_cabecalho(&partes.headers, "x-versao-aplicativo") {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "cabecalho_obrigatorio",
                "A requisicao nao possui todos os cabecalhos obrigatorios",
            );
        }
    };

    let versoes_permitidas = match estado.configuracao.versoes_aplicativos.get(&aplicativo) {
        Some(versoes) => versoes,
        None => {
            return resposta_erro(
                StatusCode::FORBIDDEN,
                "aplicativo_nao_reconhecido",
                "O aplicativo nao esta cadastrado no Alpha Core",
            );
        }
    };

    if !versao_permitida(versoes_permitidas, &versao) {
        return resposta_erro(
            StatusCode::UPGRADE_REQUIRED,
            "versao_bloqueada",
            "Esta versao do aplicativo nao esta autorizada. Atualize o aplicativo.",
        );
    }

    let token = match ler_token(&partes.headers) {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::UNAUTHORIZED,
                "autenticacao_obrigatoria",
                "Informe um token de acesso valido no formato Bearer",
            );
        }
    };

    let mut dados_token = match validar_token(&token, &estado.configuracao) {
        Ok(dados) => dados,
        Err(_) => {
            return resposta_erro(StatusCode::UNAUTHORIZED, "token_invalido", "A autenticacao da requisicao nao foi aceita");
        }
    };

    if let (Some(identidades), Some(identificador)) = (&estado.identidades, &dados_token.identificador_token) {
        match identidades.token_revogado(identificador).await {
            Ok(true) => return resposta_erro(StatusCode::UNAUTHORIZED, "token_revogado", "O token foi revogado"),
            Ok(false) => {}
            Err(_) => {
                return resposta_erro(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "cofre_indisponivel",
                    "Nao foi possivel validar o estado da identidade",
                );
            }
        }
    }

    if aplicativo == estado.configuracao.aplicativo_administrativo {
        let Some(identidades) = &estado.identidades else {
            return resposta_erro(
                StatusCode::SERVICE_UNAVAILABLE,
                "cofre_indisponivel",
                "O registro central de identidades nao esta disponivel",
            );
        };
        let permissoes_centrais = match identidades.permissoes_fundador(&dados_token.sujeito, &aplicativo).await {
            Ok(permissoes) => permissoes,
            Err(_) => {
                return resposta_erro(
                    StatusCode::FORBIDDEN,
                    "fundador_nao_autorizado",
                    "O fundador nao esta ativo no registro central do MongoDB",
                );
            }
        };
        dados_token.permissoes.retain(|permissao| {
            permissoes_centrais.iter().any(|central| central == permissao)
                || (permissao == "admin:*" && permissoes_centrais.iter().any(|central| central == "admin:*"))
        });
        match identidades.sessao_ativa(&token).await {
            Ok(true) => {}
            Ok(false) => return resposta_erro(StatusCode::UNAUTHORIZED, "sessao_inativa", "A sessao administrativa nao esta ativa no MongoDB"),
            Err(_) => {
                return resposta_erro(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "cofre_indisponivel",
                    "Nao foi possivel consultar a sessao no MongoDB",
                );
            }
        }
    }

    if dados_token.aplicativo != aplicativo {
        return resposta_erro(
            StatusCode::FORBIDDEN,
            "aplicativo_nao_corresponde",
            "O token nao pertence ao aplicativo informado",
        );
    }

    if !dados_token
        .permissoes
        .iter()
        .any(|permissao| permissao == "gateway:acessar" || permissao == "admin:*")
    {
        return resposta_erro(
            StatusCode::FORBIDDEN,
            "permissao_insuficiente",
            "O token nao possui permissao para acessar o gateway",
        );
    }

    let identificador_chave = match ler_cabecalho(&partes.headers, "x-chave-id") {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "cabecalho_obrigatorio",
                "A requisicao nao possui todos os cabecalhos obrigatorios",
            );
        }
    };

    if dados_token.identificador_chave != identificador_chave {
        return resposta_erro(
            StatusCode::FORBIDDEN,
            "chave_nao_corresponde",
            "A chave de assinatura nao pertence a identidade autenticada",
        );
    }
    if aplicativo == estado.configuracao.aplicativo_administrativo {
        let Some(identidades) = &estado.identidades else {
            return resposta_erro(
                StatusCode::SERVICE_UNAVAILABLE,
                "cofre_indisponivel",
                "O registro central de identidades nao esta disponivel",
            );
        };
        match identidades.sujeito_da_chave(&aplicativo, &identificador_chave).await {
            Ok(Some(sujeito)) if sujeito == dados_token.sujeito => {}
            _ => {
                return resposta_erro(
                    StatusCode::FORBIDDEN,
                    "chave_nao_vinculada",
                    "A chave administrativa nao pertence ao sujeito autenticado",
                );
            }
        }
    }

    let data_texto = match ler_cabecalho(&partes.headers, "x-data-assinatura") {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "cabecalho_obrigatorio",
                "A requisicao nao possui todos os cabecalhos obrigatorios",
            );
        }
    };

    let data = match data_texto.parse::<i64>() {
        Ok(valor) => valor,
        Err(_) => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "data_assinatura_invalida",
                "A data da assinatura precisa ser um horario Unix em segundos",
            );
        }
    };

    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duracao| duracao.as_secs() as i64);

    if !data_dentro_da_validade(data, agora, estado.configuracao.tolerancia_assinatura_segundos) {
        return resposta_erro(
            StatusCode::UNAUTHORIZED,
            "assinatura_fora_da_validade",
            "A assinatura esta fora da janela de tempo permitida",
        );
    }

    let nonce = match ler_cabecalho(&partes.headers, "x-nonce") {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "cabecalho_obrigatorio",
                "A requisicao nao possui todos os cabecalhos obrigatorios",
            );
        }
    };

    if !(16..=128).contains(&nonce.len())
        || !nonce
            .bytes()
            .all(|caractere| caractere.is_ascii_alphanumeric() || caractere == b'-' || caractere == b'_')
    {
        return resposta_erro(
            StatusCode::BAD_REQUEST,
            "nonce_invalido",
            "O identificador unico da requisicao possui formato invalido",
        );
    }

    let assinatura = match ler_cabecalho(&partes.headers, "x-assinatura") {
        Some(valor) => valor,
        None => {
            return resposta_erro(
                StatusCode::BAD_REQUEST,
                "cabecalho_obrigatorio",
                "A requisicao nao possui todos os cabecalhos obrigatorios",
            );
        }
    };

    let caminho = partes.uri.path_and_query().map(|valor| valor.as_str()).unwrap_or(partes.uri.path());

    let partes_assinatura = PartesAssinatura {
        metodo: partes.method.as_str(),
        caminho,
        aplicativo: &aplicativo,
        versao: &versao,
        identificador_chave: &identificador_chave,
        data: &data_texto,
        nonce: &nonce,
        token: &token,
    };
    let versao_assinatura = ler_cabecalho(&partes.headers, "x-versao-assinatura").unwrap_or_else(|| "0".to_owned());
    let conteudo_assinado = match versao_assinatura.as_str() {
        "1" => montar_conteudo_assinado(partes_assinatura, &bytes_corpo),
        "0" if estado.configuracao.aceitar_assinatura_legada => montar_conteudo_assinado_legado(partes_assinatura, &bytes_corpo),
        "0" => {
            return resposta_erro(
                StatusCode::UPGRADE_REQUIRED,
                "assinatura_legada_bloqueada",
                "Atualize o cliente para o protocolo de assinatura versao 1",
            );
        }
        _ => {
            return resposta_erro(
                StatusCode::UPGRADE_REQUIRED,
                "versao_assinatura_incompativel",
                "A versao do protocolo de assinatura nao e aceita",
            );
        }
    };

    let assinatura_valida = if aplicativo == estado.configuracao.aplicativo_administrativo {
        if let Some(identidades) = &estado.identidades {
            identidades.validar_assinatura(&aplicativo, &identificador_chave, &assinatura, &conteudo_assinado).await
        } else {
            validar_assinatura(&estado.configuracao, &aplicativo, &identificador_chave, &assinatura, &conteudo_assinado)
        }
    } else {
        validar_assinatura(&estado.configuracao, &aplicativo, &identificador_chave, &assinatura, &conteudo_assinado)
    };
    if assinatura_valida.is_err() {
        return resposta_erro(
            StatusCode::UNAUTHORIZED,
            "assinatura_invalida",
            "A assinatura digital da requisicao nao foi aceita",
        );
    }

    let validade = validade_nonce(estado.configuracao.tolerancia_assinatura_segundos);
    let nonce_novo = if let Some(identidades) = &estado.identidades {
        match identidades.registrar_nonce(&aplicativo, &identificador_chave, &nonce, validade).await {
            Ok(novo) => novo,
            Err(_) => {
                return resposta_erro(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "cofre_indisponivel",
                    "Nao foi possivel validar a unicidade da requisicao",
                );
            }
        }
    } else {
        estado
            .protetor_repeticao
            .registrar(format!("{aplicativo}:{identificador_chave}:{nonce}"), validade)
            .await
    };
    if !nonce_novo {
        return resposta_erro(StatusCode::CONFLICT, "requisicao_repetida", "Esta requisicao ja foi recebida anteriormente");
    }

    if let Some(identidades) = &estado.identidades {
        match identidades.registrar_sessao(&token, &dados_token).await {
            Ok(true) => {}
            Ok(false) => return resposta_erro(StatusCode::UNAUTHORIZED, "sessao_revogada", "A sessao do token foi revogada ou expirou"),
            Err(_) => {
                return resposta_erro(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "cofre_indisponivel",
                    "Nao foi possivel registrar a sessao de identidade",
                );
            }
        }
    }

    if !estado
        .limitador
        .permitir(format!("conta:{}", dados_token.sujeito), estado.configuracao.limite_por_conta, janela)
        .await
    {
        return resposta_erro(
            StatusCode::TOO_MANY_REQUESTS,
            "limite_por_conta",
            "O limite de requisicoes desta conta foi atingido",
        );
    }

    if let Some(telemetria) = &estado.telemetria {
        telemetria.registrar_identidade(&dados_token.sujeito, dados_token.plano.as_deref());
    }
    partes.extensions.insert(IdentidadeAutenticada {
        sujeito: dados_token.sujeito,
        aplicativo,
        versao,
        identificador_chave,
        permissoes: dados_token.permissoes,
        plano: dados_token.plano,
    });

    let requisicao_validada = Request::from_parts(partes, Body::from(bytes_corpo));
    proxima.run(requisicao_validada).await
}

pub fn versao_permitida(versoes: &[String], versao: &str) -> bool {
    versoes.iter().any(|permitida| permitida == versao)
}

pub fn ler_cabecalho(headers: &HeaderMap, nome: &'static str) -> Option<String> {
    headers
        .get(nome)
        .and_then(|valor| valor.to_str().ok())
        .filter(|valor| !valor.trim().is_empty())
        .map(str::to_owned)
}

fn ler_token(headers: &HeaderMap) -> Option<String> {
    headers
        .get(AUTHORIZATION)
        .and_then(|valor| valor.to_str().ok())
        .and_then(|valor| valor.strip_prefix("Bearer "))
        .filter(|token| !token.trim().is_empty())
        .map(str::to_owned)
}

fn resposta_erro(status: StatusCode, codigo: &str, mensagem: &str) -> Response {
    (
        status,
        Json(RespostaErro {
            codigo: codigo.to_owned(),
            mensagem: mensagem.to_owned(),
        }),
    )
        .into_response()
}

#[cfg(test)]
mod testes {
    use super::*;
    use axum::http::HeaderMap;

    #[test]
    fn permite_somente_versoes_cadastradas() {
        let versoes = vec!["1.0.0".to_owned(), "1.1.0".to_owned()];
        assert!(versao_permitida(&versoes, "1.1.0"));
        assert!(!versao_permitida(&versoes, "0.9.0"));
    }

    #[test]
    fn rejeita_cabecalho_ausente() {
        let cabecalhos = HeaderMap::new();
        assert!(ler_cabecalho(&cabecalhos, "x-aplicativo").is_none());
    }

    #[test]
    fn aceita_cabecalho_valido() {
        let mut cabecalhos = HeaderMap::new();
        cabecalhos.insert("x-aplicativo", "acta".parse().unwrap());

        assert_eq!(ler_cabecalho(&cabecalhos, "x-aplicativo").unwrap(), "acta");
    }

    #[test]
    fn rejeita_token_sem_esquema_bearer() {
        let mut cabecalhos = HeaderMap::new();
        cabecalhos.insert(AUTHORIZATION, "token".parse().unwrap());

        assert!(ler_token(&cabecalhos).is_none());
    }

    #[test]
    fn aceita_token_com_esquema_bearer() {
        let mut cabecalhos = HeaderMap::new();
        cabecalhos.insert(AUTHORIZATION, "Bearer token-valido".parse().unwrap());

        assert_eq!(ler_token(&cabecalhos).unwrap(), "token-valido");
    }
}
