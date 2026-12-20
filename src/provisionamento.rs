use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::SigningKey;
use serde::Serialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;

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
        aplicativo: "alpha-admin",
        identificador_chave: format!("admin-web-{}", Uuid::new_v4().simple()),
        chave_publica_ed25519_base64: STANDARD.encode(chave.verifying_key().to_bytes()),
        semente_privada_ed25519_base64: STANDARD.encode(semente),
    };
    println!("{}", serde_json::to_string_pretty(&pacote).map_err(|erro| erro.to_string())?);
    eprintln!("ATENCAO: a semente privada e exibida uma unica vez. Guarde-a fora do repositorio e nunca a envie por chat.");
    Ok(())
}

pub async fn gerar_credencial_recuperacao() -> Result<(), String> {
    let _ = dotenvy::dotenv();
    let uri = std::env::var("MONGODB_URI").map_err(|_| "MONGODB_URI precisa apontar para o cluster KOS".to_owned())?;
    let banco = std::env::var("MONGODB_BANCO").unwrap_or_else(|_| "Alphacore".to_owned());
    let cliente = mongodb::Client::with_uri_str(&uri)
        .await
        .map_err(|erro| format!("Falha ao conectar ao MongoDB: {erro}"))?;
    let mut segredo = Uuid::new_v4().simple().to_string();
    segredo.push_str(&Uuid::new_v4().simple().to_string());
    let hash = hex::encode(Sha256::digest(segredo.as_bytes()));
    let agora = mongodb::bson::DateTime::now();
    let expiracao = mongodb::bson::DateTime::from_millis(agora.timestamp_millis().saturating_add(30 * 24 * 60 * 60 * 1000));
    let colecao = cliente.database(&banco).collection::<mongodb::bson::Document>("identidades_recuperacoes");
    colecao
        .insert_one(mongodb::bson::doc! {
            "_id": hash,
            "estado": "disponivel",
            "criada_em": agora,
            "expira_em_data": expiracao
        })
        .await
        .map_err(|erro| format!("Falha ao registrar credencial no MongoDB: {erro}"))?;
    let expira_em_unix = (expiracao.timestamp_millis() / 1000) as u64;
    println!("{}", serde_json::json!({ "credencial_recuperacao": segredo, "expira_em_unix": expira_em_unix }));
    eprintln!("ATENCAO: a credencial foi armazenada somente como hash no MongoDB. Copie-a para um gerenciador seguro; ela sera aceita uma unica vez.");
    Ok(())
}
