use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

struct RegistroLimite {
    inicio: Instant,
    quantidade: u32,
}

pub struct Limitador {
    registros: Mutex<HashMap<String, RegistroLimite>>,
}

impl Limitador {
    pub fn novo() -> Self {
        Self {
            registros: Mutex::new(HashMap::new()),
        }
    }

    pub async fn permitir(&self, identificador: String, limite: u32, janela: Duration) -> bool {
        let agora = Instant::now();
        let mut registros = self.registros.lock().await;

        if registros.len() > 10_000 {
            registros.retain(|_, registro| agora.duration_since(registro.inicio) < janela);
        }

        if registros.len() >= 20_000 && !registros.contains_key(&identificador) {
            return false;
        }

        match registros.get_mut(&identificador) {
            Some(registro) if agora.duration_since(registro.inicio) < janela => {
                if registro.quantidade >= limite {
                    false
                } else {
                    registro.quantidade += 1;
                    true
                }
            }
            Some(registro) => {
                registro.inicio = agora;
                registro.quantidade = 1;
                true
            }
            None => {
                registros.insert(identificador, RegistroLimite { inicio: agora, quantidade: 1 });
                true
            }
        }
    }
}

impl Default for Limitador {
    fn default() -> Self {
        Self::novo()
    }
}

pub struct ProtetorRepeticao {
    registros: Mutex<HashMap<String, Instant>>,
}

impl ProtetorRepeticao {
    pub fn novo() -> Self {
        Self {
            registros: Mutex::new(HashMap::new()),
        }
    }

    pub async fn registrar(&self, identificador: String, validade: Duration) -> bool {
        let agora = Instant::now();
        let mut registros = self.registros.lock().await;

        registros.retain(|_, instante| agora.duration_since(*instante) < validade);

        if registros.contains_key(&identificador) || registros.len() >= 20_000 {
            return false;
        }

        registros.insert(identificador, agora);
        true
    }
}

impl Default for ProtetorRepeticao {
    fn default() -> Self {
        Self::novo()
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[tokio::test]
    async fn bloqueia_requisicoes_acima_do_limite() {
        let limitador = Limitador::novo();
        let janela = Duration::from_secs(30);

        assert!(limitador.permitir("conta-1".to_owned(), 2, janela).await);
        assert!(limitador.permitir("conta-1".to_owned(), 2, janela).await);
        assert!(!limitador.permitir("conta-1".to_owned(), 2, janela).await);
    }

    #[tokio::test]
    async fn aplica_limite_de_forma_atomica_sob_concorrencia() {
        use std::sync::Arc;

        let limitador = Arc::new(Limitador::novo());
        let mut tarefas = Vec::new();
        for _ in 0..100 {
            let limitador = limitador.clone();
            tarefas.push(tokio::spawn(async move {
                limitador.permitir("conta-concorrente".to_owned(), 10, Duration::from_secs(60)).await
            }));
        }
        let mut permitidas = 0;
        for tarefa in tarefas {
            if tarefa.await.unwrap() {
                permitidas += 1;
            }
        }
        assert_eq!(permitidas, 10);
    }

    #[tokio::test]
    async fn limita_memoria_de_identificadores_de_rate_limit() {
        let limitador = Limitador::novo();
        let janela = Duration::from_secs(60);
        for indice in 0..20_000 {
            assert!(limitador.permitir(format!("conta-{indice}"), 1, janela).await);
        }
        assert!(!limitador.permitir("conta-extra".to_owned(), 1, janela).await);
    }

    #[tokio::test]
    async fn separa_limites_por_identificador() {
        let limitador = Limitador::novo();
        let janela = Duration::from_secs(30);

        assert!(limitador.permitir("conta-1".to_owned(), 1, janela).await);
        assert!(limitador.permitir("conta-2".to_owned(), 1, janela).await);
    }

    #[tokio::test]
    async fn bloqueia_reutilizacao_de_nonce() {
        let protetor = ProtetorRepeticao::novo();
        let validade = Duration::from_secs(60);

        assert!(protetor.registrar("app:chave:nonce".to_owned(), validade).await);
        assert!(!protetor.registrar("app:chave:nonce".to_owned(), validade).await);
    }
}
