use std::collections::{HashMap, HashSet};
use std::env;
use std::net::SocketAddr;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{SigningKey, VerifyingKey};
use http::HeaderValue;
use sha2::{Digest, Sha256};

#[derive(Clone)]
pub struct Configuracao {
    pub mongodb_uri: String,
    pub mongodb_banco: String,
    pub url_api_publica: String,
    pub endereco: SocketAddr,
    pub nivel_log: String,
    pub confiar_ip_encaminhado: bool,
    pub segredo_token: Vec<u8>,
    pub emissor_token: String,
    pub audiencia_token: String,
    pub versoes_aplicativos: HashMap<String, Vec<String>>,
    pub chaves_aplicativos: HashMap<String, HashMap<String, VerifyingKey>>,
    pub origens_permitidas: Vec<HeaderValue>,
    pub limite_por_ip: u32,
    pub limite_por_conta: u32,
    pub janela_limite_segundos: u64,
    pub tamanho_maximo_corpo: usize,
    pub tolerancia_assinatura_segundos: u64,
    pub aceitar_assinatura_legada: bool,
    pub aplicativo_administrativo: String,
    pub sujeitos_fundadores: HashSet<String>,
    pub intervalo_telemetria_segundos: u64,
    pub retencao_telemetria_dias: u64,
    pub identificador_chave_servidor: String,
    pub chave_privada_servidor: Option<[u8; 32]>,
}

impl Configuracao {
    pub fn carregar() -> Result<Self, String> {
        let endereco = "0.0.0.0:10000".parse::<SocketAddr>().expect("Endereco de bind fixo valido");
        let mongodb_uri = ler_obrigatoria("MONGODB_URI")?;
        let mongodb_banco = ler_obrigatoria("MONGODB_BANCO")?;
        if mongodb_banco.trim().is_empty() {
            return Err("MONGODB_BANCO nao pode ficar vazio".to_owned());
        }

        Ok(Self {
            mongodb_uri,
            mongodb_banco,
            url_api_publica: "https://api.alphacore.korczaktech.com.br".to_owned(),
            endereco,
            nivel_log: "info".to_owned(),
            confiar_ip_encaminhado: false,
            segredo_token: carregar_segredo_token()?,
            emissor_token: "korczaktech".to_owned(),
            audiencia_token: "alpha-core".to_owned(),
            versoes_aplicativos: carregar_versoes_aplicativos(),
            chaves_aplicativos: carregar_chaves_aplicativos()?,
            origens_permitidas: Vec::new(),
            limite_por_ip: 120,
            limite_por_conta: 60,
            janela_limite_segundos: 60,
            tamanho_maximo_corpo: 65_536,
            tolerancia_assinatura_segundos: 300,
            aceitar_assinatura_legada: true,
            aplicativo_administrativo: "alpha-admin".to_owned(),
            sujeitos_fundadores: HashSet::new(),
            intervalo_telemetria_segundos: 60,
            retencao_telemetria_dias: 90,
            identificador_chave_servidor: "fe438682422b8103".to_owned(),
            chave_privada_servidor: Some(carregar_semente_privada_servidor()?),
        })
    }
}

fn carregar_segredo_token() -> Result<Vec<u8>, String> {
    let codificado = ler_obrigatoria("SEGREDO_JWT")?;
    let segredo = STANDARD
        .decode(codificado.as_bytes())
        .map_err(|_| "SEGREDO_JWT precisa estar em Base64 valido".to_owned())?;
    if segredo.len() < 32 {
        return Err("SEGREDO_JWT precisa possuir ao menos 32 bytes".to_owned());
    }
    Ok(segredo)
}

fn carregar_semente_privada_servidor() -> Result<[u8; 32], String> {
    let codificada = ler_obrigatoria("CHAVE_PRIVADA")?;
    let bytes = STANDARD
        .decode(codificada.as_bytes())
        .map_err(|_| "CHAVE_PRIVADA precisa estar em Base64 valido".to_owned())?;
    let semente: [u8; 32] = bytes
        .try_into()
        .map_err(|_| "CHAVE_PRIVADA precisa conter exatamente 32 bytes".to_owned())?;
    let chave = SigningKey::from_bytes(&semente);
    let identificador = hex::encode(&Sha256::digest(chave.verifying_key().to_bytes())[..8]);
    if identificador != "fe438682422b8103" {
        return Err("CHAVE_PRIVADA nao corresponde a chave publica compilada do Alpha Core".to_owned());
    }
    Ok(semente)
}

fn carregar_versoes_aplicativos() -> HashMap<String, Vec<String>> {
    [
        ("Vault", vec!["1.0.0"]),
        ("Web", vec!["1.0.0"]),
        ("Veya", vec!["1.0.0"]),
        ("Formly", vec!["1.0.0"]),
        ("Nexa", vec!["1.0.0"]),
        ("Chrona", vec!["1.0.0"]),
        ("Pulse", vec!["1.0.0"]),
        ("Acta", vec!["1.0.0"]),
        ("Memo", vec!["1.0.0"]),
        ("People", vec!["1.0.0"]),
        ("Klash", vec!["1.0.0"]),
        ("Korvo", vec!["1.0.0"]),
        ("Meet", vec!["1.0.0"]),
        ("alpha-admin", vec!["1.0.0"]),
        ("vault", vec!["0.1.0"]),
        ("alpha-core", vec!["0.2.0"]),
    ]
    .into_iter()
    .map(|(app, versoes)| (app.to_owned(), versoes.into_iter().map(str::to_owned).collect()))
    .collect()
}

fn carregar_chaves_aplicativos() -> Result<HashMap<String, HashMap<String, VerifyingKey>>, String> {
    let registros = [
        ("alpha-admin", "admin-web-01", "i20VKtEX8u70+vre3NrUVuz+v5r2OHOEnWulyGeREv4="),
        (
            "vault",
            "8ddff5b3-8196-49e1-919f-9d3eee593cd1",
            "MAfZBgXRMqC9qWr24hNDUdq6ktkuJ1rfMoDUZEaj5ek=",
        ),
        (
            "vault",
            "37cae30c-d11c-41d2-9d54-18ac270ea6ac",
            "sAc/+p5Vz2g+EwVyubRjP1baMXnJZtgdHjOJ5JGQRxk=",
        ),
        ("alpha-core", "fe438682422b8103", "lwiqziV7/1ggOiPVjTo5qSZ03ZozBRrrfnjq0/rUM18="),
    ];
    let mut apps: HashMap<String, HashMap<String, VerifyingKey>> = HashMap::new();
    for (app, id, encoded) in registros {
        let bytes = STANDARD
            .decode(encoded)
            .map_err(|_| format!("Chave publica compilada invalida: {app}/{id}"))?;
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| format!("Tamanho de chave publica compilada invalido: {app}/{id}"))?;
        let key = VerifyingKey::from_bytes(&bytes).map_err(|_| format!("Chave Ed25519 compilada invalida: {app}/{id}"))?;
        apps.entry(app.to_owned()).or_default().insert(id.to_owned(), key);
    }
    Ok(apps)
}

fn ler_obrigatoria(nome: &str) -> Result<String, String> {
    let valor = env::var(nome).map_err(|_| format!("A variavel {nome} e obrigatoria"))?;
    if valor.trim().is_empty() {
        return Err(format!("A variavel {nome} nao pode ficar vazia"));
    }
    Ok(valor)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn rejeita_endereco_invalido() {
        assert!("endereco-invalido".parse::<SocketAddr>().is_err());
    }

    #[test]
    fn aceita_endereco_padrao() {
        let endereco = "0.0.0.0:10000".parse::<SocketAddr>().unwrap();
        assert_eq!(endereco.port(), 10000);
    }
}
