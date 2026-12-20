use std::collections::{HashMap, HashSet};
use std::env;
use std::net::SocketAddr;

use ed25519_dalek::VerifyingKey;
use http::HeaderValue;

#[derive(Clone)]
pub struct Configuracao {
    pub mongodb_uri: String,
    pub mongodb_banco: String,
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
        let _ = dotenvy::dotenv();

        let endereco = ler_variavel("BIND_ADDR", "0.0.0.0:10000")?
            .parse::<SocketAddr>()
            .map_err(|erro| format!("BIND_ADDR invalido: {erro}"))?;
        let mongodb_uri = ler_obrigatoria("MONGODB_URI")?;
        let mongodb_banco = ler_variavel("MONGODB_BANCO", "Alphacore")?;
        if mongodb_banco.trim().is_empty() {
            return Err("MONGODB_BANCO nao pode ficar vazio".to_owned());
        }

        Ok(Self {
            mongodb_uri,
            mongodb_banco,
            endereco,
            nivel_log: ler_variavel("LOG_LEVEL", "info")?,
            confiar_ip_encaminhado: false,
            segredo_token: Vec::new(),
            emissor_token: "korczaktech".to_owned(),
            audiencia_token: "alpha-core".to_owned(),
            versoes_aplicativos: HashMap::new(),
            chaves_aplicativos: HashMap::new(),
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
            identificador_chave_servidor: "alpha-core-01".to_owned(),
            chave_privada_servidor: None,
        })
    }
}

fn ler_variavel(nome: &str, padrao: &str) -> Result<String, String> {
    match env::var(nome) {
        Ok(valor) => Ok(valor),
        Err(env::VarError::NotPresent) => Ok(padrao.to_owned()),
        Err(erro) => Err(format!("Nao foi possivel ler {nome}: {erro}")),
    }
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
