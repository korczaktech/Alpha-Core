use std::sync::Arc;

use futures_util::TryStreamExt;
use mongodb::bson::{doc, DateTime};
use mongodb::options::{IndexOptions, ReturnDocument};
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::configuracao::Configuracao;

#[derive(Clone)]
pub struct ServicoEventos {
    eventos: Collection<DocumentoEvento>,
    inscricoes: Collection<DocumentoInscricao>,
}

#[allow(dead_code)]
#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoEvento {
    #[serde(rename = "_id")]
    id: String,
    id_evento: String,
    origem: String,
    destino: String,
    tipo: String,
    dados: Value,
    criado_em: i64,
    expira_em: i64,
    expira_em_data: DateTime,
    estado: String,
    tentativas: u32,
    disponivel_em: i64,
    idempotencia: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoInscricao {
    aplicativo: String,
    tipo: String,
    ativo: bool,
}

#[derive(Debug, Deserialize)]
pub struct NovaInscricao {
    pub tipos: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct NovoEvento {
    pub tipo: String,
    pub dados: Value,
    pub destinatario: Option<String>,
    pub chave_idempotencia: String,
    pub validade_segundos: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct LimiteConsulta {
    pub limite: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ResultadoPublicacao {
    pub id_evento: String,
    pub entregas_criadas: usize,
    pub repetido: bool,
}

#[derive(Debug, Serialize)]
pub struct EventoRecebido {
    pub id: String,
    pub id_evento: String,
    pub origem: String,
    pub tipo: String,
    pub dados: Value,
    pub criado_em: i64,
    pub expira_em: i64,
    pub tentativas: u32,
}

#[derive(Debug, Serialize)]
pub struct ResultadoOperacao {
    pub concluido: bool,
}

impl ServicoEventos {
    pub async fn conectar(configuracao: &Configuracao) -> Result<Arc<Self>, String> {
        let cliente = Client::with_uri_str(&configuracao.mongodb_uri)
            .await
            .map_err(|erro| format!("Falha ao conectar ao MongoDB: {erro}"))?;
        let banco = cliente.database(&configuracao.mongodb_banco);
        let eventos = banco.collection::<DocumentoEvento>("eventos");
        let inscricoes = banco.collection::<DocumentoInscricao>("inscricoes_eventos");

        let indice_idempotencia = IndexModel::builder()
            .keys(doc! { "origem": 1, "destino": 1, "idempotencia": 1 })
            .options(IndexOptions::builder().unique(true).name("evento_idempotencia".to_owned()).build())
            .build();
        eventos
            .create_index(indice_idempotencia)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de idempotencia: {erro}"))?;

        let indice_fila = IndexModel::builder()
            .keys(doc! { "destino": 1, "estado": 1, "disponivel_em": 1, "criado_em": 1 })
            .options(IndexOptions::builder().name("fila_eventos".to_owned()).build())
            .build();
        eventos
            .create_index(indice_fila)
            .await
            .map_err(|erro| format!("Falha ao preparar indice da fila: {erro}"))?;

        let indice_expiracao = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(IndexOptions::builder().expire_after(std::time::Duration::ZERO).name("expiracao_eventos".to_owned()).build())
            .build();
        eventos
            .create_index(indice_expiracao)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de expiracao: {erro}"))?;

        let indice_inscricao = IndexModel::builder()
            .keys(doc! { "aplicativo": 1, "tipo": 1 })
            .options(IndexOptions::builder().unique(true).name("inscricao_aplicativo_tipo".to_owned()).build())
            .build();
        inscricoes
            .create_index(indice_inscricao)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de inscricoes: {erro}"))?;

        Ok(Arc::new(Self { eventos, inscricoes }))
    }

    pub async fn inscrever(&self, aplicativo: &str, tipos: Vec<String>) -> Result<usize, String> {
        if tipos.len() > 50 {
            return Err("Informe no maximo 50 tipos de evento".to_owned());
        }
        for tipo in &tipos {
            validar_tipo(tipo)?;
        }
        let agora = agora();
        self.inscricoes.update_many(
            doc! { "aplicativo": aplicativo },
            doc! { "$set": { "ativo": false } },
        ).await.map_err(|erro| format!("Falha ao atualizar inscricoes: {erro}"))?;
        let mut total = 0;
        for tipo in tipos {
            let id = format!("{aplicativo}:{tipo}");
            self.inscricoes
                .update_one(
                    doc! { "_id": &id },
                    doc! { "$set": { "aplicativo": aplicativo, "tipo": &tipo, "ativo": true }, "$setOnInsert": { "criado_em": agora } },
                )
                .upsert(true)
                .await
                .map_err(|erro| format!("Falha ao registrar inscricao: {erro}"))?;
            total += 1;
        }
        Ok(total)
    }

    pub async fn publicar(&self, origem: &str, novo: NovoEvento) -> Result<ResultadoPublicacao, String> {
        validar_tipo(&novo.tipo)?;
        if novo.chave_idempotencia.trim().is_empty() || novo.chave_idempotencia.len() > 128 {
            return Err("A chave de idempotencia precisa ter entre 1 e 128 caracteres".to_owned());
        }
        if novo.dados.is_null() {
            return Err("Os dados do evento nao podem ser nulos".to_owned());
        }
        if let Some(destino) = &novo.destinatario {
            if destino.trim().is_empty() || destino == origem {
                return Err("O destinatario informado e invalido".to_owned());
            }
        }

        let validade = novo.validade_segundos.unwrap_or(604_800).clamp(60, 2_592_000);
        let agora = agora();
        let expira_em = agora.saturating_add(validade as i64);
        let inscricoes = self.inscricoes.find(doc! { "tipo": &novo.tipo, "ativo": true }).await
            .map_err(|erro| format!("Falha ao consultar inscricoes: {erro}"))?;
        let mut inscricoes = inscricoes;
        let mut destinos = Vec::new();
        while let Some(inscricao) = inscricoes.try_next().await
            .map_err(|erro| format!("Falha ao ler inscricoes: {erro}"))? {
            if inscricao.ativo && inscricao.tipo == novo.tipo && inscricao.aplicativo != origem
                && novo.destinatario.as_ref().is_none_or(|destino| destino == &inscricao.aplicativo)
            {
                destinos.push(inscricao.aplicativo);
            }
        }
        destinos.sort();
        destinos.dedup();

        let id_evento = Uuid::new_v4().to_string();
        let mut criadas = 0;
        for destino in destinos {
            let documento = DocumentoEvento {
                id: Uuid::new_v4().to_string(),
                id_evento: id_evento.clone(),
                origem: origem.to_owned(),
                destino,
                tipo: novo.tipo.clone(),
                dados: novo.dados.clone(),
                criado_em: agora,
                expira_em,
                expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
                estado: "pendente".to_owned(),
                tentativas: 0,
                disponivel_em: agora,
                idempotencia: novo.chave_idempotencia.clone(),
            };
            match self.eventos.insert_one(documento).await {
                Ok(_) => criadas += 1,
                Err(erro) if erro.to_string().contains("E11000") => {
                    return Ok(ResultadoPublicacao {
                        id_evento,
                        entregas_criadas: 0,
                        repetido: true,
                    });
                }
                Err(erro) => return Err(format!("Falha ao persistir evento: {erro}")),
            }
        }

        Ok(ResultadoPublicacao {
            id_evento,
            entregas_criadas: criadas,
            repetido: false,
        })
    }

    pub async fn receber(&self, aplicativo: &str, limite: i64) -> Result<Vec<EventoRecebido>, String> {
        let quantidade = limite.clamp(1, 50);
        let agora = agora();
        let mut recebidos = Vec::new();

        self.eventos.update_many(
            doc! { "estado": "em_entrega", "tentativas": { "$gte": 8 }, "disponivel_em": { "$lte": agora } },
            doc! { "$set": { "estado": "falhou" } },
        ).await.map_err(|erro| format!("Falha ao encerrar entregas esgotadas: {erro}"))?;

        for _ in 0..quantidade {
            let evento = self.eventos
                .find_one_and_update(
                    doc! {
                        "destino": aplicativo,
                        "estado": { "$in": ["pendente", "em_entrega"] },
                        "tentativas": { "$lt": 8 },
                        "disponivel_em": { "$lte": agora },
                        "expira_em": { "$gt": agora }
                    },
                    doc! {
                        "$set": { "estado": "em_entrega", "disponivel_em": agora.saturating_add(60) },
                        "$inc": { "tentativas": 1 }
                    },
                )
                .sort(doc! { "criado_em": 1 })
                .return_document(ReturnDocument::After)
                .await
                .map_err(|erro| format!("Falha ao retirar evento da fila: {erro}"))?;

            let Some(evento) = evento else {
                break;
            };

            let _ = evento.expira_em_data;
            recebidos.push(EventoRecebido {
                id: evento.id,
                id_evento: evento.id_evento,
                origem: evento.origem,
                tipo: evento.tipo,
                dados: evento.dados,
                criado_em: evento.criado_em,
                expira_em: evento.expira_em,
                tentativas: evento.tentativas,
            });
        }

        Ok(recebidos)
    }

    pub async fn confirmar(&self, aplicativo: &str, id: &str) -> Result<bool, String> {
        let resultado = self.eventos.update_one(
            doc! { "_id": id, "destino": aplicativo, "estado": "em_entrega" },
            doc! { "$set": { "estado": "entregue", "entregue_em": agora() } },
        ).await.map_err(|erro| format!("Falha ao confirmar evento: {erro}"))?;
        Ok(resultado.modified_count == 1)
    }

    pub async fn falhar(&self, aplicativo: &str, id: &str) -> Result<bool, String> {
        let evento = self.eventos.find_one(doc! { "_id": id, "destino": aplicativo, "estado": "em_entrega" })
            .await.map_err(|erro| format!("Falha ao consultar evento: {erro}"))?;
        let Some(evento) = evento else {
            return Ok(false);
        };
        let agora = agora();
        let estado = if evento.tentativas >= 8 { "falhou" } else { "pendente" };
        let espera = 2_i64.saturating_pow(evento.tentativas.min(10));
        let resultado = self.eventos.update_one(
            doc! { "_id": id, "destino": aplicativo, "estado": "em_entrega" },
            doc! { "$set": { "estado": estado, "disponivel_em": agora.saturating_add(espera) } },
        ).await.map_err(|erro| format!("Falha ao reagendar evento: {erro}"))?;
        Ok(resultado.modified_count == 1)
    }

d::sync::Arc;

use futures_util::TryStreamExt;
use mongodb::bson::{doc, DateTime};
use mongodb::options::{IndexOptions, ReturnDocument};
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use uuid::Uuid;

use crate::configuracao::Configuracao;

#[derive(Clone)]
pub struct ServicoEventos {
    eventos: Collection<DocumentoEvento>,
    inscricoes: Collection<DocumentoInscricao>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoEvento {
    #[serde(rename = "_id")]
    id: String,
    id_evento: String,
    origem: String,
    destino: String,
    tipo: String,
    dados: Value,
    criado_em: i64,
    expira_em: i64,
    expira_em_data: DateTime,
    estado: String,
    tentativas: u32,
    disponivel_em: i64,
    idempotencia: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoInscricao {
    #[serde(rename = "_id")]
    id: String,
    aplicativo: String,
    tipo: String,
    ativo: bool,
    criado_em: i64,
}

#[derive(Debug, Deserialize)]
pub struct NovaInscricao {
    pub tipos: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct NovoEvento {
    pub tipo: String,
    pub dados: Value,
    pub destinatario: Option<String>,
    pub chave_idempotencia: String,
    pub validade_segundos: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct LimiteConsulta {
    pub limite: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct ResultadoPublicacao {
    pub id_evento: String,
    pub entregas_criadas: usize,
    pub repetido: bool,
}

#[derive(Debug, Serialize)]
pub struct EventoRecebido {
    pub id: String,
    pub origem: String,
    pub tipo: String,
    pub dados: Value,
    pub criado_em: i64,
    pub expira_em: i64,
    pub tentativas: u32,
}

#[derive(Debug, Serialize)]
pub struct ResultadoOperacao {
    pub concluido: bool,
}

impl ServicoEventos {
    pub async fn conectar(configuracao: &Configuracao) -> Result<Arc<Self>, String> {
        let cliente = Client::with_uri_str(&configuracao.mongodb_uri)
            .await
            .map_err(|erro| format!("Falha ao conectar ao MongoDB: {erro}"))?;
        let banco = cliente.database(&configuracao.mongodb_banco);
        let eventos = banco.collection::<DocumentoEvento>("eventos");
        let inscricoes = banco.collection::<DocumentoInscricao>("inscricoes_eventos");

        let indice_idempotencia = IndexModel::builder()
            .keys(doc! { "origem": 1, "destino": 1, "idempotencia": 1 })
            .options(IndexOptions::builder().unique(true).name("evento_idempotencia".to_owned()).build())
            .build();
        eventos
            .create_index(indice_idempotencia)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de idempotencia: {erro}"))?;

        let indice_fila = IndexModel::builder()
            .keys(doc! { "destino": 1, "estado": 1, "disponivel_em": 1, "criado_em": 1 })
            .options(IndexOptions::builder().name("fila_eventos".to_owned()).build())
            .build();
        eventos
            .create_index(indice_fila)
            .await
            .map_err(|erro| format!("Falha ao preparar indice da fila: {erro}"))?;

        let indice_expiracao = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(IndexOptions::builder().expire_after(std::time::Duration::ZERO).name("expiracao_eventos".to_owned()).build())
            .build();
        eventos
            .create_index(indice_expiracao)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de expiracao: {erro}"))?;

        let indice_inscricao = IndexModel::builder()
            .keys(doc! { "aplicativo": 1, "tipo": 1 })
            .options(IndexOptions::builder().unique(true).name("inscricao_aplicativo_tipo".to_owned()).build())
            .build();
        inscricoes
            .create_index(indice_inscricao)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de inscricoes: {erro}"))?;

        Ok(Arc::new(Self { eventos, inscricoes }))
    }

    pub async fn inscrever(&self, aplicativo: &str, tipos: Vec<String>) -> Result<usize, String> {
        if tipos.is_empty() || tipos.len() > 50 {
            return Err("Informe entre 1 e 50 tipos de evento".to_owned());
        }
        let agora = agora();
        self.inscricoes.update_many(
            doc! { "aplicativo": aplicativo },
            doc! { "$set": { "ativo": false } },
        ).await.map_err(|erro| format!("Falha ao atualizar inscricoes: {erro}"))?;
        let mut total = 0;
        for tipo in tipos {
            validar_tipo(&tipo)?;
            let id = format!("{aplicativo}:{tipo}");
            self.inscricoes
                .update_one(
                    doc! { "_id": &id },
                    doc! { "$set": { "aplicativo": aplicativo, "tipo": &tipo, "ativo": true }, "$setOnInsert": { "criado_em": agora } },
                )
                .upsert(true)
                .await
                .map_err(|erro| format!("Falha ao registrar inscricao: {erro}"))?;
            total += 1;
        }
        Ok(total)
    }

    pub async fn publicar(&self, origem: &str, novo: NovoEvento) -> Result<ResultadoPublicacao, String> {
        validar_tipo(&novo.tipo)?;
        if novo.chave_idempotencia.trim().is_empty() || novo.chave_idempotencia.len() > 128 {
            return Err("A chave de idempotencia precisa ter entre 1 e 128 caracteres".to_owned());
        }
        if novo.dados.is_null() {
            return Err("Os dados do evento nao podem ser nulos".to_owned());
        }
        if let Some(destino) = &novo.destinatario {
            if destino.trim().is_empty() || destino == origem {
                return Err("O destinatario informado e invalido".to_owned());
            }
        }

        let validade = novo.validade_segundos.unwrap_or(604_800).clamp(60, 2_592_000);
        let agora = agora();
        let expira_em = agora.saturating_add(validade as i64);
        let inscricoes = self.inscricoes.find(doc! { "tipo": &novo.tipo, "ativo": true }).await
            .map_err(|erro| format!("Falha ao consultar inscricoes: {erro}"))?;
        let mut inscricoes = inscricoes;
        let mut destinos = Vec::new();
        while let Some(inscricao) = inscricoes.try_next().await
            .map_err(|erro| format!("Falha ao ler inscricoes: {erro}"))? {
            if inscricao.aplicativo != origem
                && novo.destinatario.as_ref().is_none_or(|destino| destino == &inscricao.aplicativo)
            {
                destinos.push(inscricao.aplicativo);
            }
        }
        destinos.sort();
        destinos.dedup();

        let id_evento = Uuid::new_v4().to_string();
        let mut criadas = 0;
        for destino in destinos {
            let documento = DocumentoEvento {
                id: Uuid::new_v4().to_string(),
                id_evento: id_evento.clone(),
                origem: origem.to_owned(),
                destino,
                tipo: novo.tipo.clone(),
                dados: novo.dados.clone(),
                criado_em: agora,
                expira_em,
                expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
                estado: "pendente".to_owned(),
                tentativas: 0,
                disponivel_em: agora,
                idempotencia: novo.chave_idempotencia.clone(),
            };
            match self.eventos.insert_one(documento).await {
                Ok(_) => criadas += 1,
                Err(erro) if erro.to_string().contains("E11000") => {
                    return Ok(ResultadoPublicacao {
                        id_evento,
                        entregas_criadas: 0,
                        repetido: true,
                    });
                }
                Err(erro) => return Err(format!("Falha ao persistir evento: {erro}")),
            }
        }

        Ok(ResultadoPublicacao {
            id_evento,
            entregas_criadas: criadas,
            repetido: false,
        })
    }

    pub async fn receber(&self, aplicativo: &str, limite: i64) -> Result<Vec<EventoRecebido>, String> {
        let quantidade = limite.clamp(1, 50);
        let agora = agora();
        let mut recebidos = Vec::new();

        self.eventos.update_many(
            doc! { "estado": "em_entrega", "tentativas": { "$gte": 8 }, "disponivel_em": { "$lte": agora } },
            doc! { "$set": { "estado": "falhou" } },
        ).await.map_err(|erro| format!("Falha ao encerrar entregas esgotadas: {erro}"))?;

        for _ in 0..quantidade {
            let evento = self.eventos
                .find_one_and_update(
                    doc! {
                        "destino": aplicativo,
                        "estado": { "$in": ["pendente", "em_entrega"] },
                        "tentativas": { "$lt": 8 },
                        "disponivel_em": { "$lte": agora },
                        "expira_em": { "$gt": agora }
                    },
                    doc! {
                        "$set": { "estado": "em_entrega", "disponivel_em": agora.saturating_add(60) },
                        "$inc": { "tentativas": 1 }
                    },
                )
                .sort(doc! { "criado_em": 1 })
                .return_document(ReturnDocument::After)
                .await
                .map_err(|erro| format!("Falha ao retirar evento da fila: {erro}"))?;

            let Some(evento) = evento else {
                break;
            };

            recebidos.push(EventoRecebido {
                id: evento.id,
                origem: evento.origem,
                tipo: evento.tipo,
                dados: evento.dados,
                criado_em: evento.criado_em,
                expira_em: evento.expira_em,
                tentativas: evento.tentativas,
            });
        }

        Ok(recebidos)
    }

    pub async fn confirmar(&self, aplicativo: &str, id: &str) -> Result<bool, String> {
        let resultado = self.eventos.update_one(
            doc! { "_id": id, "destino": aplicativo, "estado": "em_entrega" },
            doc! { "$set": { "estado": "entregue", "entregue_em": agora() } },
        ).await.map_err(|erro| format!("Falha ao confirmar evento: {erro}"))?;
        Ok(resultado.modified_count == 1)
    }

    pub async fn falhar(&self, aplicativo: &str, id: &str) -> Result<bool, String> {
        let evento = self.eventos.find_one(doc! { "_id": id, "destino": aplicativo, "estado": "em_entrega" })
            .await.map_err(|erro| format!("Falha ao consultar evento: {erro}"))?;
        let Some(evento) = evento else {
            return Ok(false);
        };
        let agora = agora();
        let estado = if evento.tentativas >= 8 { "falhou" } else { "pendente" };
        let espera = 2_i64.saturating_pow(evento.tentativas.min(10));
        let resultado = self.eventos.update_one(
            doc! { "_id": id, "destino": aplicativo, "estado": "em_entrega" },
            doc! { "$set": { "estado": estado, "disponivel_em": agora.saturating_add(espera) } },
        ).await.map_err(|erro| format!("Falha ao reagendar evento: {erro}"))?;
        Ok(resultado.modified_count == 1)
    }
}

fn validar_tipo(tipo: &str) -> Result<(), String> {
    if tipo.is_empty() || tipo.len() > 100
        || !tipo.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'.' || c == b'_' || c == b'-')
    {
        return Err("O tipo do evento possui formato invalido".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn aceita_tipos_de_evento_validos() {
        assert!(validar_tipo("vault.arquivo_criado").is_ok());
        assert!(validar_tipo("acta-tarefa.atualizada").is_ok());
    }

    #[test]
    fn rejeita_tipos_de_evento_invalidos() {
        assert!(validar_tipo("").is_err());
        assert!(validar_tipo("evento invalido").is_err());
        assert!(validar_tipo("evento/invalido").is_err());
    }
}

fn agora() -> i64 {
    DateTime::now().timestamp_millis() / 1000
}
