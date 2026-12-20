use std::collections::{HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::VerifyingKey;
use http::HeaderValue;
use mongodb::bson::{DateTime, doc};
use mongodb::Client;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::configuracao::Configuracao;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoConfiguracaoCentral {
    #[serde(rename = "_id")]
    id: String,
    segredo_jwt_base64: String,
    emissor_token: String,
    audiencia_token: String,
    versoes_aplicativos: HashMap<String, Vec<String>>,
    chaves_aplicativos: HashMap<String, HashMap<String, String>>,
    origens_permitidas: Vec<String>,
    limite_por_ip: u32,
    limite_por_conta: u32,
    janela_limite_segundos: u64,
    tamanho_maximo_corpo: usize,
    tolerancia_assinatura_segundos: u64,
    aceitar_assinatura_legada: bool,
    aplicativo_administrativo: String,
    sujeitos_fundadores: HashSet<String>,
    intervalo_telemetria_segundos: u64,
    retencao_telemetria_dias: u64,
    identificador_chave_servidor: String,
    chave_privada_servidor_base64: Option<String>,
}

pub async fn carregar_ou_migrar(cliente: &Client, configuracao: &mut Configuracao) -> Result<(), String> {
    let banco = cliente.database(&configuracao.mongodb_banco);
    let colecao = banco.collection::<DocumentoConfiguracaoCentral>("configuracao_sistema");
    let documento = match colecao.find_one(doc! { "_id": "principal" }).await
        .map_err(|erro| format!("Falha ao consultar configuracao central no MongoDB: {erro}"))? {
        Some(documento) => documento,
        None => {
            let segredo = if configuracao.segredo_token.len() >= 32 {
                configuracao.segredo_token.clone()
            } else {
                let mut bytes = [0_u8; 32];
                bytes[..16].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
                bytes[16..].copy_from_slice(uuid::Uuid::new_v4().as_bytes());
                bytes.to_vec()
            };
            let chaves_aplicativos = configuracao.chaves_aplicativos.iter().map(|(app, chaves)| {
                (app.clone(), chaves.iter().map(|(id, chave)| (id.clone(), STANDARD.encode(chave.to_bytes()))).collect())
            }).collect();
            let mut versoes_aplicativos = configuracao.versoes_aplicativos.clone();
            if versoes_aplicativos.is_empty() {
                versoes_aplicativos.insert("alpha-admin".to_owned(), vec!["1.0.0".to_owned()]);
            }
            let documento = DocumentoConfiguracaoCentral {
                id: "principal".to_owned(),
                segredo_jwt_base64: STANDARD.encode(&segredo),
                emissor_token: configuracao.emissor_token.clone(),
                audiencia_token: configuracao.audiencia_token.clone(),
                versoes_aplicativos,
                chaves_aplicativos,
                origens_permitidas: configuracao.origens_permitidas.iter().filter_map(|origem| origem.to_str().ok().map(str::to_owned)).collect(),
                limite_por_ip: configuracao.limite_por_ip,
                limite_por_conta: configuracao.limite_por_conta,
                janela_limite_segundos: configuracao.janela_limite_segundos,
                tamanho_maximo_corpo: configuracao.tamanho_maximo_corpo,
                tolerancia_assinatura_segundos: configuracao.tolerancia_assinatura_segundos,
                aceitar_assinatura_legada: configuracao.aceitar_assinatura_legada,
                aplicativo_administrativo: configuracao.aplicativo_administrativo.clone(),
                sujeitos_fundadores: configuracao.sujeitos_fundadores.clone(),
                intervalo_telemetria_segundos: configuracao.intervalo_telemetria_segundos,
                retencao_telemetria_dias: configuracao.retencao_telemetria_dias,
                identificador_chave_servidor: configuracao.identificador_chave_servidor.clone(),
                chave_privada_servidor_base64: configuracao.chave_privada_servidor.map(|chave| STANDARD.encode(chave)),
            };
            match colecao.insert_one(documento.clone()).await {
                Ok(_) => documento,
                Err(erro) if erro.to_string().contains("E11000") => colecao.find_one(doc! { "_id": "principal" }).await
                    .map_err(|falha| format!("Falha ao recuperar configuracao central concorrente: {falha}"))?
                    .ok_or_else(|| "Configuracao central nao foi criada".to_owned())?,
                Err(erro) => return Err(format!("Falha ao migrar configuracao para MongoDB: {erro}")),
            }
        }
    };

    if documento.id != "principal" {
        return Err("Identificador da configuracao central invalido".to_owned());
    }
    let segredo = STANDARD.decode(&documento.segredo_jwt_base64)
        .map_err(|_| "Segredo JWT armazenado no MongoDB possui Base64 invalido".to_owned())?;
    if segredo.len() < 32 {
        return Err("Segredo JWT centralizado precisa possuir ao menos 32 bytes".to_owned());
    }
    configuracao.segredo_token = segredo;
    configuracao.emissor_token = documento.emissor_token;
    configuracao.audiencia_token = documento.audiencia_token;
    configuracao.versoes_aplicativos = documento.versoes_aplicativos;
    configuracao.chaves_aplicativos = decodificar_chaves(documento.chaves_aplicativos)?;
    configuracao.origens_permitidas = documento.origens_permitidas.into_iter().map(|origem| {
        if !origem.starts_with("https://") && !origem.starts_with("http://") {
            return Err(format!("Origem CORS invalida na configuracao central: {origem}"));
        }
        HeaderValue::from_str(&origem).map_err(|erro| format!("Origem CORS invalida na configuracao central: {erro}"))
    }).collect::<Result<Vec<_>, _>>()?;
    configuracao.limite_por_ip = documento.limite_por_ip;
    configuracao.limite_por_conta = documento.limite_por_conta;
    configuracao.janela_limite_segundos = documento.janela_limite_segundos;
    configuracao.tamanho_maximo_corpo = documento.tamanho_maximo_corpo;
    configuracao.tolerancia_assinatura_segundos = documento.tolerancia_assinatura_segundos;
    configuracao.aceitar_assinatura_legada = documento.aceitar_assinatura_legada;
    configuracao.aplicativo_administrativo = documento.aplicativo_administrativo;
    configuracao.sujeitos_fundadores = documento.sujeitos_fundadores;
    configuracao.intervalo_telemetria_segundos = documento.intervalo_telemetria_segundos;
    configuracao.retencao_telemetria_dias = documento.retencao_telemetria_dias;
    configuracao.identificador_chave_servidor = documento.identificador_chave_servidor;
    configuracao.chave_privada_servidor = documento.chave_privada_servidor_base64.map(|valor| {
        let bytes = STANDARD.decode(valor).map_err(|_| "Chave privada do servidor no MongoDB possui Base64 invalido".to_owned())?;
        bytes.try_into().map_err(|_| "Chave privada do servidor no MongoDB precisa conter 32 bytes".to_owned())
    }).transpose()?;

    migrar_credencial_recuperacao_legada(cliente, &configuracao.mongodb_banco).await?;
    Ok(())
}

fn decodificar_chaves(origem: HashMap<String, HashMap<String, String>>) -> Result<HashMap<String, HashMap<String, VerifyingKey>>, String> {
    let mut aplicativos = HashMap::new();
    for (aplicativo, chaves) in origem {
        let mut validas = HashMap::new();
        for (identificador, codificada) in chaves {
            let bytes = STANDARD.decode(codificada).map_err(|_| format!("Chave publica invalida no MongoDB: {aplicativo}/{identificador}"))?;
            let bytes: [u8; 32] = bytes.try_into().map_err(|_| format!("Chave publica com tamanho invalido: {aplicativo}/{identificador}"))?;
            let chave = VerifyingKey::from_bytes(&bytes).map_err(|_| format!("Chave Ed25519 invalida: {aplicativo}/{identificador}"))?;
            validas.insert(identificador, chave);
        }
        aplicativos.insert(aplicativo, validas);
    }
    Ok(aplicativos)
}

async fn migrar_credencial_recuperacao_legada(cliente: &Client, banco: &str) -> Result<(), String> {
    let Ok(credencial) = std::env::var("ALPHA_CORE_RECOVERY_TOKEN") else { return Ok(()); };
    if credencial.len() < 32 { return Err("A credencial de recuperacao legada possui tamanho invalido".to_owned()); }
    let hash = hex::encode(Sha256::digest(credencial.as_bytes()));
    let colecao = cliente.database(banco).collection::<mongodb::bson::Document>("identidades_recuperacoes");
    let agora = DateTime::now();
    let expiracao = DateTime::from_millis(agora.timestamp_millis().saturating_add(365 * 24 * 60 * 60 * 1000));
    let documento = doc! { "_id": hash, "estado": "disponivel", "criada_em": agora, "expira_em_data": expiracao };
    match colecao.insert_one(documento).await {
        Ok(_) => Ok(()),
        Err(erro) if erro.to_string().contains("E11000") => Ok(()),
        Err(erro) => Err(format!("Falha ao migrar credencial de recuperacao para MongoDB: {erro}")),
    }
}
