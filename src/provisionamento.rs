use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::SigningKey;
use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
use serde::Serialize;
use uuid::Uuid;

use crate::modelos::DadosToken;

const APLICATIVO: &str = "alpha-admin";
#[derive(Serialize)]
struct PacoteProvisionamento<'a> {
    sujeito_fundador: &'a str,
    aplicativo: &'a str,
    versao_aplicativo: &'a str,
    identificador_chave: &'a str,
    arquivo_chaves_publicas: serde_json::Value,
    semente_privada_ed25519_base64: String,
    jwt_administrativo: String,
    expira_em_unix: u64,
}

#[derive(Serialize)]
struct PacoteChaveRecuperacao {
    aplicativo: &'static str,
    identificador_chave: String,
    chave_publica_ed25519_base64: String,
    semente_privada_ed25519_base64: String,
}

pub fn gerar_chave_recuperacao() -> Result<(), String> {
    let mut semente = [0_u8; 32];
    semente[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    semente[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    let chave = SigningKey::from_bytes(&semente);
    let pacote = PacoteChaveRecuperacao {
        aplicativo: APLICATIVO,
        identificador_chave: format!("admin-web-{}", Uuid::new_v4().simple()),
        chave_publica_ed25519_base64: STANDARD.encode(chave.verifying_key().to_bytes()),
        semente_privada_ed25519_base64: STANDARD.encode(semente),
    };
    println!("{}", serde_json::to_string_pretty(&pacote).map_err(|erro| erro.to_string())?);
    eprintln!("ATENCAO: a semente privada e exibida uma unica vez. Guarde-a fora do repositorio e nunca a envie por chat.");
    Ok(())
}

pub fn provisionar_fundador(versao: &str) -> Result<(), String> {
    let versao = versao.trim();
    if versao.is_empty() || versao.len() > 64 || !versao.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_' | b'+')) {
        return Err("Versao invalida. Use uma versao como 1.0.0.".to_owned());
    }

    let segredo = std::env::var("CHAVE_TOKEN").map_err(|_| "CHAVE_TOKEN nao esta disponivel neste ambiente".to_owned())?;
    if segredo.as_bytes().len() < 32 {
        return Err("CHAVE_TOKEN precisa ter pelo menos 32 bytes".to_owned());
    }
    let emissor = std::env::var("EMISSOR_TOKEN").unwrap_or_else(|_| "korczaktech".to_owned());
    let audiencia = std::env::var("AUDIENCIA_TOKEN").unwrap_or_else(|_| "alpha-core".to_owned());

    let mut semente = [0_u8; 32];
    semente[..16].copy_from_slice(Uuid::new_v4().as_bytes());
    semente[16..].copy_from_slice(Uuid::new_v4().as_bytes());
    let chave = SigningKey::from_bytes(&semente);
    let identificador_chave = format!("admin-web-{}", Uuid::new_v4().simple());
    let sujeito = format!("fundador-{}", Uuid::new_v4());
    let agora = SystemTime::now().duration_since(UNIX_EPOCH).map_err(|e| e.to_string())?.as_secs();
    let expiracao = agora.saturating_add(3600);

    let claims = DadosToken {
        sujeito: sujeito.clone(),
        aplicativo: APLICATIVO.to_owned(),
        identificador_chave: identificador_chave.clone(),
        permissoes: vec![
            "gateway:acessar".to_owned(),
            "telemetria:ler".to_owned(),
            "governanca:ler".to_owned(),
            "identidade:gerenciar".to_owned(),
        ],
        expira_em: expiracao,
        emissor: emissor.clone(),
        audiencia: audiencia.clone(),
        plano: Some("fundador".to_owned()),
        identificador_token: Some(Uuid::new_v4().to_string()),
    };
    let token = encode(
        &Header::new(Algorithm::HS256),
        &claims,
        &EncodingKey::from_secret(segredo.as_bytes()),
    ).map_err(|e| format!("Falha ao emitir JWT: {e}"))?;

    let chaves_publicas = serde_json::json!({
        "alpha-admin": {
            (identificador_chave.clone()): STANDARD.encode(chave.verifying_key().to_bytes())
        }
    });
    let pacote = PacoteProvisionamento {
        sujeito_fundador: &sujeito,
        aplicativo: APLICATIVO,
        versao_aplicativo: versao,
        identificador_chave: &identificador_chave,
        arquivo_chaves_publicas: chaves_publicas,
        semente_privada_ed25519_base64: STANDARD.encode(semente),
        jwt_administrativo: token,
        expira_em_unix: expiracao,
    };
    let saida = serde_json::to_string_pretty(&pacote).map_err(|e| e.to_string())?;
    println!("{saida}");
    eprintln!("ATENCAO: o pacote contem uma chave privada e um JWT. Guarde-o em local seguro; nao o envie por chat, nao o versione e nao o publique.");
    Ok(())
}
