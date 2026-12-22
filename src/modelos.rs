use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct DadosToken {
    #[serde(rename = "sub")]
    pub sujeito: String,
    #[serde(rename = "app")]
    pub aplicativo: String,
    #[serde(rename = "chave_id")]
    pub identificador_chave: String,
    #[serde(rename = "permissoes")]
    pub permissoes: Vec<String>,
    #[serde(rename = "exp")]
    pub expira_em: u64,
    #[serde(rename = "iss")]
    pub emissor: String,
    #[serde(rename = "aud")]
    pub audiencia: String,
    #[serde(default)]
    pub plano: Option<String>,
    #[serde(default, rename = "jti")]
    pub identificador_token: Option<String>,
}

#[derive(Clone, Debug)]
pub struct IdentidadeAutenticada {
    pub sujeito: String,
    pub aplicativo: String,
    pub versao: String,
    pub identificador_chave: String,
    pub permissoes: Vec<String>,
    pub plano: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct RespostaErro {
    pub codigo: String,
    pub mensagem: String,
}

#[derive(Debug, Serialize)]
pub struct RespostaSaude {
    pub servico: String,
    pub estado: String,
    pub versao: String,
}

#[derive(Debug, Serialize)]
pub struct RespostaGateway {
    pub autorizado: bool,
    pub sujeito: String,
    pub aplicativo: String,
    pub permissoes: Vec<String>,
}
