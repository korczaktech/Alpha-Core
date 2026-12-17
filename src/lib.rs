pub mod configuracao;
pub mod eventos;
pub mod gateway;
pub mod limites;
pub mod modelos;
pub mod seguranca;
pub mod sincronizacao;
pub mod servidor;

pub const NOME_SERVICO: &str = "alpha-core";
pub const VERSAO_SERVICO: &str = env!("CARGO_PKG_VERSION");
