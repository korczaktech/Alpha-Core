pub mod armazenamento;
pub mod configuracao;
pub mod configuracao_central;
pub mod criptografia;
pub mod eventos;
pub mod gateway;
pub mod identidades;
pub mod limites;
pub mod modelos;
pub mod provisionamento;
pub mod seguranca;
pub mod servidor;
pub mod sincronizacao;
pub mod telemetria;

pub const NOME_SERVICO: &str = "alpha-core";
pub const VERSAO_SERVICO: &str = env!("CARGO_PKG_VERSION");
