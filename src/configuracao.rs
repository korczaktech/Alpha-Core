use std::collections::{HashMap, HashSet};
use std::env;
use std::net::SocketAddr;
use std::str::FromStr;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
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

        let segredo_token = ler_obrigatoria("CHAVE_TOKEN")?;
        let mongodb_uri = ler_obrigatoria("MONGODB_URI")?;
        let mongodb_banco = ler_variavel("MONGODB_BANCO", "alpha_core")?;
        validar_tamanho_segredo_token(&segredo_token)?;

        let identificador_chave_servidor = ler_variavel("IDENTIFICADOR_CHAVE_SERVIDOR", "alpha-core-01")?;
        if identificador_chave_servidor.trim().is_empty()
            || identificador_chave_servidor.len() > 128
            || !identificador_chave_servidor
                .bytes()
                .all(|caractere| caractere.is_ascii_alphanumeric() || matches!(caractere, b'.' | b'_' | b'-'))
        {
            return Err("IDENTIFICADOR_CHAVE_SERVIDOR possui formato invalido".to_owned());
        }
        let aceitar_assinatura_legada = ler_variavel("ACEITAR_ASSINATURA_LEGADA", "true")?
            .parse::<bool>()
            .map_err(|erro| format!("ACEITAR_ASSINATURA_LEGADA invalido: {erro}"))?;
        let chave_privada_servidor = match env::var("CHAVE_PRIVADA_SERVIDOR") {
            Ok(valor) if !valor.trim().is_empty() => {
                let bytes = STANDARD
                    .decode(valor.trim())
                    .map_err(|_| "CHAVE_PRIVADA_SERVIDOR precisa estar em Base64".to_owned())?;
                let chave: [u8; 32] = bytes
                    .try_into()
                    .map_err(|_| "CHAVE_PRIVADA_SERVIDOR precisa conter 32 bytes Ed25519".to_owned())?;
                Some(chave)
            }
            Ok(_) | Err(env::VarError::NotPresent) => None,
            Err(erro) => return Err(format!("Nao foi possivel ler CHAVE_PRIVADA_SERVIDOR: {erro}")),
        };

        let emissor_token = ler_variavel("EMISSOR_TOKEN", "korczaktech")?;
        let audiencia_token = ler_variavel("AUDIENCIA_TOKEN", "alpha-core")?;

        let versoes_texto = ler_arquivo_ou_variavel("/etc/secrets/VERSOES_APLICATIVOS.JSON", "VERSOES_APLICATIVOS", None)?;
        let versoes_aplicativos: HashMap<String, Vec<String>> =
            serde_json::from_str(&versoes_texto).map_err(|erro| format!("Arquivo VERSOES_APLICATIVOS.JSON invalido: {erro}"))?;

        if versoes_aplicativos
            .values()
            .any(|versoes| versoes.is_empty() || versoes.iter().any(|v| v.trim().is_empty()))
        {
            return Err("Cada aplicativo cadastrado precisa ter pelo menos uma versao permitida".to_owned());
        }

        let chaves_texto = ler_arquivo_ou_variavel("/etc/secrets/CHAVES_PUBLICAS.JSON", "CHAVES_PUBLICAS_APLICATIVOS", Some("{}"))?;
        let chaves_json = if chaves_texto.trim().is_empty() { "{}" } else { chaves_texto.as_str() };
        let chaves_codificadas: HashMap<String, HashMap<String, String>> =
            serde_json::from_str(chaves_json).map_err(|erro| format!("Arquivo CHAVES_PUBLICAS.JSON invalido: {erro}"))?;

        let mut chaves_aplicativos = HashMap::new();

        for (aplicativo, chaves) in chaves_codificadas {
            let mut chaves_validas = HashMap::new();

            for (identificador, chave_texto) in chaves {
                let bytes = STANDARD
                    .decode(chave_texto)
                    .map_err(|erro| format!("Chave publica invalida em {aplicativo}: {erro}"))?;
                let bytes: [u8; 32] = bytes.try_into().map_err(|_| format!("A chave publica de {aplicativo} precisa ter 32 bytes"))?;
                let chave = VerifyingKey::from_bytes(&bytes).map_err(|erro| format!("Chave publica invalida em {aplicativo}: {erro}"))?;
                chaves_validas.insert(identificador, chave);
            }

            if !chaves_validas.is_empty() {
                chaves_aplicativos.insert(aplicativo, chaves_validas);
            }
        }

        let origens_texto = ler_variavel("ORIGENS_PERMITIDAS", "[]")?;
        let origens: Vec<String> = serde_json::from_str(&origens_texto).map_err(|erro| format!("ORIGENS_PERMITIDAS invalido: {erro}"))?;
        let mut origens_permitidas = Vec::new();

        for origem in origens {
            if !origem.starts_with("https://") && !origem.starts_with("http://") {
                return Err(format!("Origem CORS precisa usar HTTP ou HTTPS: {origem}"));
            }
            let valor = HeaderValue::from_str(&origem).map_err(|erro| format!("Origem permitida invalida: {erro}"))?;
            origens_permitidas.push(valor);
        }

        let aplicativo_administrativo = ler_variavel("APLICATIVO_ADMINISTRATIVO", "alpha-admin")?.trim().to_owned();
        if aplicativo_administrativo.trim().is_empty() {
            return Err("APLICATIVO_ADMINISTRATIVO nao pode ficar vazio".to_owned());
        }
        let sujeitos_texto = ler_variavel("SUJEITOS_FUNDADORES", "[]")?;
        let sujeitos_lista: Vec<String> = serde_json::from_str(&sujeitos_texto).map_err(|erro| format!("SUJEITOS_FUNDADORES invalido: {erro}"))?;
        if sujeitos_lista.iter().any(|sujeito| sujeito.trim().is_empty()) {
            return Err("SUJEITOS_FUNDADORES nao pode conter identificadores vazios".to_owned());
        }
        let sujeitos_fundadores: HashSet<String> = sujeitos_lista.into_iter().map(|sujeito| sujeito.trim().to_owned()).collect();
        if !sujeitos_fundadores.is_empty()
            && (!versoes_aplicativos.contains_key(&aplicativo_administrativo) || !chaves_aplicativos.contains_key(&aplicativo_administrativo))
        {
            return Err(
                "O aplicativo administrativo precisa estar cadastrado com versoes e chaves publicas quando SUJEITOS_FUNDADORES estiver configurado".to_owned(),
            );
        }
        let intervalo_telemetria_segundos = ler_numero("INTERVALO_TELEMETRIA_SEGUNDOS", 60)?;
        let retencao_telemetria_dias = ler_numero("RETENCAO_TELEMETRIA_DIAS", 90)?;
        if intervalo_telemetria_segundos < 10 || !(1..=3650).contains(&retencao_telemetria_dias) {
            return Err("Intervalo de telemetria precisa ser >= 10 segundos e retencao entre 1 e 3650 dias".to_owned());
        }

        let configuracao = Self {
            mongodb_uri,
            mongodb_banco,
            endereco,
            nivel_log: ler_variavel("LOG_LEVEL", "info")?,
            confiar_ip_encaminhado: ler_variavel("CONFIAR_IP_ENCAMINHADO", "false")?
                .parse::<bool>()
                .map_err(|erro| format!("CONFIAR_IP_ENCAMINHADO invalido: {erro}"))?,
            segredo_token: segredo_token.into_bytes(),
            emissor_token,
            audiencia_token,
            versoes_aplicativos,
            chaves_aplicativos,
            origens_permitidas,
            limite_por_ip: ler_numero("LIMITE_REQUISICOES_IP", 120)?,
            limite_por_conta: ler_numero("LIMITE_REQUISICOES_CONTA", 60)?,
            janela_limite_segundos: ler_numero("JANELA_LIMITE_SEGUNDOS", 60)?,
            tamanho_maximo_corpo: ler_numero("TAMANHO_MAXIMO_CORPO_BYTES", 65_536)?,
            tolerancia_assinatura_segundos: ler_numero("TOLERANCIA_ASSINATURA_SEGUNDOS", 300)?,
            aceitar_assinatura_legada,
            aplicativo_administrativo,
            sujeitos_fundadores,
            intervalo_telemetria_segundos,
            retencao_telemetria_dias,
            identificador_chave_servidor,
            chave_privada_servidor,
        };

        if configuracao.limite_por_ip == 0
            || configuracao.limite_por_conta == 0
            || configuracao.janela_limite_segundos == 0
            || configuracao.tamanho_maximo_corpo == 0
            || configuracao.tolerancia_assinatura_segundos == 0
        {
            return Err("Limites e tempos configurados precisam ser maiores que zero".to_owned());
        }

        if configuracao.tamanho_maximo_corpo > 1_048_576 {
            return Err("TAMANHO_MAXIMO_CORPO_BYTES nao pode ultrapassar 1 MiB".to_owned());
        }

        if configuracao.emissor_token.trim().is_empty() || configuracao.audiencia_token.trim().is_empty() || configuracao.mongodb_banco.trim().is_empty() {
            return Err("EMISSOR_TOKEN e AUDIENCIA_TOKEN nao podem ficar vazios".to_owned());
        }

        Ok(configuracao)
    }
}

fn validar_tamanho_segredo_token(segredo: &str) -> Result<(), String> {
    if segredo.len() < 32 {
        return Err("CHAVE_TOKEN precisa ter pelo menos 32 bytes".to_owned());
    }
    Ok(())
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

fn ler_numero<T>(nome: &str, padrao: T) -> Result<T, String>
where
    T: FromStr,
    T::Err: std::fmt::Display,
{
    match env::var(nome) {
        Ok(valor) => valor.parse::<T>().map_err(|erro| format!("Valor invalido para {nome}: {erro}")),
        Err(env::VarError::NotPresent) => Ok(padrao),
        Err(erro) => Err(format!("Nao foi possivel ler {nome}: {erro}")),
    }
}

fn ler_arquivo_ou_variavel(caminho: &str, nome_variavel: &str, padrao: Option<&str>) -> Result<String, String> {
    match std::fs::read_to_string(caminho) {
        Ok(valor) if !valor.trim().is_empty() => return Ok(valor),
        Ok(_) => {}
        Err(erro) if erro.kind() == std::io::ErrorKind::NotFound => {}
        Err(erro) => return Err(format!("Nao foi possivel ler {caminho}: {erro}")),
    }

    match env::var(nome_variavel) {
        Ok(valor) if !valor.trim().is_empty() => Ok(valor),
        Ok(_) => padrao
            .map(str::to_owned)
            .ok_or_else(|| format!("O arquivo {caminho} ou a variavel {nome_variavel} precisa conter dados")),
        Err(env::VarError::NotPresent) => padrao
            .map(str::to_owned)
            .ok_or_else(|| format!("Configure o arquivo {caminho} ou a variavel {nome_variavel}")),
        Err(erro) => Err(format!("Nao foi possivel ler {nome_variavel}: {erro}")),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn rejeita_endereco_invalido() {
        assert!("endereco-invalido".parse::<SocketAddr>().is_err());
    }

    #[test]
    fn rejeita_segredo_token_curto() {
        assert!(validar_tamanho_segredo_token("curta").is_err());
    }

    #[test]
    fn aceita_segredo_token_com_tamanho_minimo() {
        assert!(validar_tamanho_segredo_token("12345678901234567890123456789012").is_ok());
    }

    #[test]
    fn rejeita_json_de_versoes_invalido() {
        assert!(serde_json::from_str::<HashMap<String, Vec<String>>>("nao-e-json").is_err());
    }
}
