use alpha_core::servidor::executar;

#[tokio::main]
async fn main() {
    if let Err(erro) = executar().await {
        eprintln!("Falha ao iniciar o Alpha Core: {erro}");
        std::process::exit(1);
    }
}
