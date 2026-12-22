use std::collections::{HashMap, HashSet};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use chacha20poly1305::{
    ChaCha20Poly1305, Nonce,
    aead::{Aead, KeyInit},
};
use ed25519_dalek::VerifyingKey;
use http::HeaderValue;
use mongodb::Client;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::configuracao::Configuracao;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoConfiguracaoCentral {
    #[serde(rename = "_id")]
    id: String,
    #[serde(default)]
    segredo_jwt_cifrado_base64: Option<String>,
    #[serde(default)]
    segredo_jwt_base64: Option<String>,
    #[serde(default)]
    url_api_publica: Option<String>,
    emissor_token: String,
    audiencia_token: String,
    confiar_ip_encaminhado: bool,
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
}

pub async fn carregar_ou_migrar(cliente: &Client, configuracao: &mut Configuracao) -> Result<(), String> {
    let banco = cliente.database(&configuracao.mongodb_banco);
    let colecao = banco.collection::<DocumentoConfiguracaoCentral>("configuracao_sistema");
    let mut documento = match colecao
        .find_one(doc! { "_id": "principal" })
        .await
        .map_err(|erro| format!("Falha ao consultar configuracao central no MongoDB: {erro}"))?
    {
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
            let chaves_aplicativos = configuracao
                .chaves_aplicativos
                .iter()
                .map(|(app, chaves)| {
                    (
                        app.clone(),
                        chaves.iter().map(|(id, chave)| (id.clone(), STANDARD.encode(chave.to_bytes()))).collect(),
                    )
                })
                .collect();
            let mut versoes_aplicativos = configuracao.versoes_aplicativos.clone();
            if versoes_aplicativos.is_empty() {
                versoes_aplicativos.insert("alpha-admin".to_owned(), vec!["1.0.0".to_owned()]);
            }
            let documento = DocumentoConfiguracaoCentral {
                id: "principal".to_owned(),
                segredo_jwt_cifrado_base64: Some(cifrar_segredo(&segredo, &configuracao.mongodb_uri)?),
                segredo_jwt_base64: None,
                url_api_publica: Some(configuracao.url_api_publica.clone()),
                emissor_token: configuracao.emissor_token.clone(),
                audiencia_token: configuracao.audiencia_token.clone(),
                confiar_ip_encaminhado: configuracao.confiar_ip_encaminhado,
                versoes_aplicativos,
                chaves_aplicativos,
                origens_permitidas: configuracao
                    .origens_permitidas
                    .iter()
                    .filter_map(|origem| origem.to_str().ok().map(str::to_owned))
                    .collect(),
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
            };
            match colecao.insert_one(documento.clone()).await {
                Ok(_) => documento,
                Err(erro) if erro.to_string().contains("E11000") => colecao
                    .find_one(doc! { "_id": "principal" })
                    .await
                    .map_err(|falha| format!("Falha ao recuperar configuracao central concorrente: {falha}"))?
                    .ok_or_else(|| "Configuracao central nao foi criada".to_owned())?,
                Err(erro) => return Err(format!("Falha ao migrar configuracao para MongoDB: {erro}")),
            }
        }
    };

    if documento.id != "principal" {
        return Err("Identificador da configuracao central invalido".to_owned());
    }

    let url_api_publica = documento
        .url_api_publica
        .clone()
        .unwrap_or_else(|| configuracao.url_api_publica.clone());
    if !url_api_publica.starts_with("https://") {
        return Err("URL publica da API precisa usar HTTPS".to_owned());
    }
    if documento.url_api_publica.is_none() {
        colecao
            .update_one(
                doc! { "_id": "principal", "url_api_publica": { "$exists": false } },
                doc! { "$set": { "url_api_publica": &url_api_publica } },
            )
            .await
            .map_err(|erro| format!("Falha ao migrar URL publica da API para MongoDB: {erro}"))?;
    }
    configuracao.url_api_publica = url_api_publica;

    let segredo = if let Some(cifrado) = documento.segredo_jwt_cifrado_base64.as_deref() {
        decifrar_segredo(cifrado, &configuracao.mongodb_uri)?
    } else if let Some(legado) = documento.segredo_jwt_base64.as_deref() {
        let segredo = STANDARD
            .decode(legado)
            .map_err(|_| "Segredo JWT legado no MongoDB possui Base64 invalido".to_owned())?;
        let cifrado = cifrar_segredo(&segredo, &configuracao.mongodb_uri)?;
        colecao
            .update_one(
                doc! { "_id": "principal", "segredo_jwt_base64": legado },
                doc! { "$set": { "segredo_jwt_cifrado_base64": cifrado.clone() }, "$unset": { "segredo_jwt_base64": "" } },
            )
            .await
            .map_err(|erro| format!("Falha ao cifrar segredo JWT legado no MongoDB: {erro}"))?;
        documento.segredo_jwt_cifrado_base64 = Some(cifrado);
        documento.segredo_jwt_base64 = None;
        segredo
    } else {
        return Err("Configuracao central nao possui segredo JWT".to_owned());
    };

    if segredo.len() < 32 {
        return Err("Segredo JWT centralizado precisa possuir ao menos 32 bytes".to_owned());
    }
    configuracao.segredo_token = segredo;
    configuracao.emissor_token = documento.emissor_token;
    configuracao.audiencia_token = documento.audiencia_token;
    configuracao.confiar_ip_encaminhado = documento.confiar_ip_encaminhado;
    configuracao.versoes_aplicativos = documento.versoes_aplicativos;
    configuracao.chaves_aplicativos = decodificar_chaves(documento.chaves_aplicativos)?;
    configuracao.origens_permitidas = documento
        .origens_permitidas
        .into_iter()
        .map(|origem| {
            if !origem.starts_with("https://") && !origem.starts_with("http://") {
                return Err(format!("Origem CORS invalida na configuracao central: {origem}"));
            }
            HeaderValue::from_str(&origem).map_err(|erro| format!("Origem CORS invalida na configuracao central: {erro}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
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
    configuracao.chave_privada_servidor = None;

    Ok(())
}

fn chave_cifragem(uri_mongodb: &str) -> [u8; 32] {
    let mut hash = Sha256::new();
    hash.update(b"korczaktech/alpha-core/configuracao-sistema/jwt-secret/v1");
    hash.update([0]);
    hash.update(uri_mongodb.as_bytes());
    hash.finalize().into()
}

fn cifrar_segredo(segredo: &[u8], uri_mongodb: &str) -> Result<String, String> {
    let chave = chave_cifragem(uri_mongodb);
    let cifra = ChaCha20Poly1305::new_from_slice(&chave).map_err(|_| "Nao foi possivel inicializar cifra do segredo JWT".to_owned())?;
    let uuid = uuid::Uuid::new_v4();
    let nonce_bytes = &uuid.as_bytes()[..12];
    let nonce = Nonce::from_slice(nonce_bytes);
    let cifrado = cifra.encrypt(nonce, segredo).map_err(|_| "Nao foi possivel cifrar segredo JWT".to_owned())?;
    let mut pacote = nonce_bytes.to_vec();
    pacote.extend_from_slice(&cifrado);
    Ok(STANDARD.encode(pacote))
}

fn decifrar_segredo(pacote_base64: &str, uri_mongodb: &str) -> Result<Vec<u8>, String> {
    let pacote = STANDARD
        .decode(pacote_base64)
        .map_err(|_| "Segredo JWT cifrado no MongoDB possui Base64 invalido".to_owned())?;
    if pacote.len() < 12 + 16 {
        return Err("Pacote cifrado do segredo JWT esta truncado".to_owned());
    }
    let chave = chave_cifragem(uri_mongodb);
    let cifra = ChaCha20Poly1305::new_from_slice(&chave).map_err(|_| "Nao foi possivel inicializar cifra do segredo JWT".to_owned())?;
    let nonce = Nonce::from_slice(&pacote[..12]);
    cifra
        .decrypt(nonce, &pacote[12..])
        .map_err(|_| "Nao foi possivel decifrar segredo JWT; verifique a credencial de conexao MongoDB".to_owned())
}

fn decodificar_chaves(origem: HashMap<String, HashMap<String, String>>) -> Result<HashMap<String, HashMap<String, VerifyingKey>>, String> {
    let mut aplicativos = HashMap::new();
    for (aplicativo, chaves) in origem {
        let mut validas = HashMap::new();
        for (identificador, codificada) in chaves {
            let bytes = STANDARD
                .decode(codificada)
                .map_err(|_| format!("Chave publica invalida no MongoDB: {aplicativo}/{identificador}"))?;
            let bytes: [u8; 32] = bytes
                .try_into()
                .map_err(|_| format!("Chave publica com tamanho invalido: {aplicativo}/{identificador}"))?;
            let chave = VerifyingKey::from_bytes(&bytes).map_err(|_| format!("Chave Ed25519 invalida: {aplicativo}/{identificador}"))?;
            validas.insert(identificador, chave);
        }
        aplicativos.insert(aplicativo, validas);
    }
    Ok(aplicativos)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cifra_e_decifra_segredo_jwt() {
        let segredo = b"segredo-jwt-de-teste-com-tamanho-suficiente";
        let uri = "mongodb+srv://usuario:senha@cluster.example.net/Alphacore";
        let cifrado = cifrar_segredo(segredo, uri).unwrap();
        assert_ne!(cifrado, STANDARD.encode(segredo));
        assert_eq!(decifrar_segredo(&cifrado, uri).unwrap(), segredo);
    }

    #[test]
    fn rejeita_segredo_jwt_cifrado_com_uri_diferente() {
        let segredo = b"segredo-jwt-de-teste-com-tamanho-suficiente";
        let uri = "mongodb+srv://usuario:senha@cluster-a.example.net";
        let cifrado = cifrar_segredo(segredo, uri).unwrap();
        assert!(decifrar_segredo(&cifrado, "mongodb+srv://usuario:outra-senha@cluster-a.example.net").is_err());
    }

    #[test]
    fn rejeita_pacote_cifrado_adulterado() {
        let segredo = b"segredo-jwt-de-teste-com-tamanho-suficiente";
        let uri = "mongodb+srv://usuario:senha@cluster.example.net";
        let mut pacote = STANDARD.decode(cifrar_segredo(segredo, uri).unwrap()).unwrap();
        let ultimo = pacote.len() - 1;
        pacote[ultimo] ^= 0x01;
        assert!(decifrar_segredo(&STANDARD.encode(pacote), uri).is_err());
    }
}
