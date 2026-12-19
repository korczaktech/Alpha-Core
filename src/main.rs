use alpha_core::provisionamento::{gerar_chave_recuperacao, provisionar_fundador};
use alpha_core::servidor::executar;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let argumentos: Vec<String> = std::env::args().collect();
    if argumentos.get(1).map(String::as_str) == Some("gerar-chave-recuperacao") {
        if let Err(erro) = gerar_chave_recuperacao() {
            eprintln!("Falha ao gerar chave de recuperacao: {erro}");
            std::process::exit(1);
        }
        return;
    }

    if argumentos.get(1).map(String::as_str) == Some("provisionar-fundador") {
        let versao = argumentos.get(2).map(String::as_str).unwrap_or("1.0.0");
        if let Err(erro) = provisionar_fundador(versao) {
            eprintln!("Falha no provisionamento do fundador: {erro}");
            std::process::exit(1);
        }
        return;
    }

    if let Err(erro) = executar().await {
        eprintln!("Falha ao iniciar o Alpha Core: {erro}");
        std::process::exit(1);
    }
}
