use std::sync::Arc;

use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, Document, doc, oid::ObjectId};
use mongodb::options::IndexOptions;
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;

const VALIDADE_PADRAO: u64 = 2_592_000;
const TAMANHO_MAXIMO_DADOS: usize = 24_576;
const LIMITE_MAXIMO: i64 = 100;

#[derive(Clone)]
pub struct ServicoSincronizacao {
    deltas: Collection<DocumentoDelta>,
    inscricoes: Collection<DocumentoInscricao>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoDelta {
    #[serde(rename = "_id")]
    id: ObjectId,
    origem: String,
    sujeito: String,
    destinos: Vec<String>,
    recurso: String,
    recurso_id: String,
    operacao: String,
    versao: u64,
    dados: Value,
    criado_em: i64,
    expira_em: i64,
    expira_em_data: DateTime,
    idempotencia: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoInscricao {
    #[serde(rename = "_id")]
    id: String,
    aplicativo: String,
    recurso: String,
    ativo: bool,
}

#[derive(Debug, Deserialize)]
pub struct NovaInscricaoSincronizacao {
    pub recursos: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct NovoDelta {
    pub recurso: String,
    pub recurso_id: String,
    pub operacao: String,
    pub versao: u64,
    pub dados: Value,
    pub destinatario: Option<String>,
    pub chave_idempotencia: String,
    pub validade_segundos: Option<u64>,
}

#[derive(Debug, Deserialize)]
pub struct ConsultaDeltas {
    pub cursor: Option<String>,
    pub limite: Option<i64>,
}

#[derive(Debug, Serialize)]
pub struct DeltaRecebido {
    pub id: String,
    pub origem: String,
    pub recurso: String,
    pub recurso_id: String,
    pub operacao: String,
    pub versao: u64,
    pub dados: Value,
    pub criado_em: i64,
}

#[derive(Debug, Serialize)]
pub struct ResultadoConsultaDeltas {
    pub deltas: Vec<DeltaRecebido>,
    pub cursor_anterior: Option<String>,
    pub proximo_cursor: Option<String>,
    pub mais_dados: bool,
}

#[derive(Debug, Serialize)]
pub struct ResultadoPublicacaoDelta {
    pub id_delta: String,
    pub destinos: usize,
    pub repetido: bool,
}

impl ServicoSincronizacao {
    pub async fn conectar(cliente: &Client, banco_nome: &str) -> Result<Arc<Self>, String> {
        let banco = cliente.database(banco_nome);
        let deltas = banco.collection::<DocumentoDelta>("deltas");
        let inscricoes = banco.collection::<DocumentoInscricao>("inscricoes_sincronizacao");

        let indice_idempotencia = IndexModel::builder()
            .keys(doc! { "sujeito": 1, "origem": 1, "idempotencia": 1 })
            .options(IndexOptions::builder().unique(true).name("delta_idempotencia".to_owned()).build())
            .build();
        deltas
            .create_index(indice_idempotencia)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de idempotencia dos deltas: {erro}"))?;

        let indice_destinos = IndexModel::builder()
            .keys(doc! { "destinos": 1, "sujeito": 1, "_id": 1 })
            .options(IndexOptions::builder().name("delta_destinos_conta_cursor".to_owned()).build())
            .build();
        deltas
            .create_index(indice_destinos)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de consulta dos deltas: {erro}"))?;

        let indice_expiracao = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .expire_after(std::time::Duration::ZERO)
                    .name("delta_expiracao".to_owned())
                    .build(),
            )
            .build();
        deltas
            .create_index(indice_expiracao)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de expiracao dos deltas: {erro}"))?;

        let indice_inscricoes = IndexModel::builder()
            .keys(doc! { "aplicativo": 1, "recurso": 1 })
            .options(IndexOptions::builder().unique(true).name("inscricao_sincronizacao".to_owned()).build())
            .build();
        inscricoes
            .create_index(indice_inscricoes)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de inscricoes de sincronizacao: {erro}"))?;

        Ok(Arc::new(Self { deltas, inscricoes }))
    }

    pub async fn inscrever(&self, aplicativo: &str, recursos: Vec<String>) -> Result<usize, String> {
        if recursos.len() > 50 {
            return Err("entrada:Informe no maximo 50 recursos para sincronizacao".to_owned());
        }
        for recurso in &recursos {
            validar_nome(recurso, "recurso")?;
        }

        self.inscricoes
            .update_many(doc! { "aplicativo": aplicativo }, doc! { "$set": { "ativo": false } })
            .await
            .map_err(|erro| format!("Falha ao atualizar inscricoes de sincronizacao: {erro}"))?;

        for recurso in &recursos {
            let id = format!("{aplicativo}:{recurso}");
            self.inscricoes
                .update_one(
                    doc! { "_id": &id },
                    doc! {
                        "$set": {
                            "aplicativo": aplicativo,
                            "recurso": recurso,
                            "ativo": true
                        }
                    },
                )
                .upsert(true)
                .await
                .map_err(|erro| format!("Falha ao registrar inscricao de sincronizacao: {erro}"))?;
        }
        Ok(recursos.len())
    }

    pub async fn publicar(&self, origem: &str, sujeito: &str, novo: NovoDelta) -> Result<ResultadoPublicacaoDelta, String> {
        validar_nome(&novo.recurso, "recurso")?;
        validar_nome(&novo.recurso_id, "identificador do recurso")?;
        validar_operacao(&novo.operacao)?;
        if novo.versao == 0 {
            return Err("entrada:A versao do recurso precisa ser maior que zero".to_owned());
        }
        validar_dados(&novo.dados)?;
        validar_idempotencia(&novo.chave_idempotencia)?;
        if let Some(destino) = &novo.destinatario {
            validar_nome(destino, "destinatario")?;
            if destino == origem {
                return Err("entrada:O destinatario informado e invalido".to_owned());
            }
        }

        if let Some(existente) = self
            .deltas
            .find_one(doc! { "sujeito": sujeito, "origem": origem, "idempotencia": &novo.chave_idempotencia })
            .await
            .map_err(|erro| format!("Falha ao consultar idempotencia do delta: {erro}"))?
        {
            return Ok(ResultadoPublicacaoDelta {
                id_delta: existente.id.to_hex(),
                destinos: existente.destinos.len(),
                repetido: true,
            });
        }

        let mut cursor = self
            .inscricoes
            .find(doc! { "recurso": &novo.recurso, "ativo": true })
            .await
            .map_err(|erro| format!("Falha ao consultar inscricoes de sincronizacao: {erro}"))?;

        let mut destinos = Vec::new();
        while let Some(inscricao) = cursor
            .try_next()
            .await
            .map_err(|erro| format!("Falha ao ler inscricoes de sincronizacao: {erro}"))?
        {
            if inscricao.id != format!("{}:{}", inscricao.aplicativo, inscricao.recurso) {
                return Err("Inscricao de sincronizacao possui identificador inconsistente".to_owned());
            }
            if inscricao.ativo
                && inscricao.recurso == novo.recurso
                && inscricao.aplicativo != origem
                && novo.destinatario.as_ref().is_none_or(|destino| destino == &inscricao.aplicativo)
            {
                destinos.push(inscricao.aplicativo);
            }
        }
        destinos.sort();
        destinos.dedup();

        let agora = DateTime::now().timestamp_millis() / 1000;
        let validade = novo.validade_segundos.unwrap_or(VALIDADE_PADRAO).clamp(60, VALIDADE_PADRAO);
        let expira_em = agora.saturating_add(validade as i64);
        let chave_idempotencia = novo.chave_idempotencia.clone();
        let documento = DocumentoDelta {
            id: ObjectId::new(),
            origem: origem.to_owned(),
            sujeito: sujeito.to_owned(),
            destinos: destinos.clone(),
            recurso: novo.recurso,
            recurso_id: novo.recurso_id,
            operacao: novo.operacao,
            versao: novo.versao,
            dados: novo.dados,
            criado_em: agora,
            expira_em,
            expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
            idempotencia: chave_idempotencia.clone(),
        };
        let id_delta = documento.id.to_hex();

        match self.deltas.insert_one(documento).await {
            Ok(_) => Ok(ResultadoPublicacaoDelta {
                id_delta,
                destinos: destinos.len(),
                repetido: false,
            }),
            Err(erro) if erro.to_string().contains("E11000") => {
                let existente = self
                    .deltas
                    .find_one(doc! { "sujeito": sujeito, "origem": origem, "idempotencia": &chave_idempotencia })
                    .await
                    .map_err(|consulta| format!("Falha ao recuperar delta repetido: {consulta}"))?;
                let Some(existente) = existente else {
                    return Err("entrada:A chave de idempotencia ja foi utilizada".to_owned());
                };
                Ok(ResultadoPublicacaoDelta {
                    id_delta: existente.id.to_hex(),
                    destinos: existente.destinos.len(),
                    repetido: true,
                })
            }
            Err(erro) => Err(format!("Falha ao persistir delta: {erro}")),
        }
    }

    pub async fn consultar(&self, aplicativo: &str, sujeito: &str, consulta: ConsultaDeltas) -> Result<ResultadoConsultaDeltas, String> {
        let cursor = consulta.cursor.as_deref().map(validar_cursor).transpose()?;
        let limite = consulta.limite.unwrap_or(50).clamp(1, LIMITE_MAXIMO);
        let agora = DateTime::now().timestamp_millis() / 1000;
        let mut filtro: Document = doc! { "destinos": aplicativo, "sujeito": sujeito, "expira_em": { "$gt": agora } };
        if let Some(cursor) = cursor {
            filtro.insert("_id", doc! { "$gt": cursor });
        }

        let mut cursor_documentos = self
            .deltas
            .find(filtro)
            .sort(doc! { "_id": 1 })
            .limit(limite + 1)
            .await
            .map_err(|erro| format!("Falha ao consultar deltas: {erro}"))?;

        let mut documentos = Vec::new();
        while let Some(delta) = cursor_documentos.try_next().await.map_err(|erro| format!("Falha ao ler deltas: {erro}"))? {
            if delta.sujeito != sujeito
                || delta.expira_em <= agora
                || delta.expira_em_data.timestamp_millis() / 1000 != delta.expira_em
                || delta.idempotencia.trim().is_empty()
            {
                return Err("Delta persistido possui campos inconsistentes; sincronizacao bloqueada".to_owned());
            }
            documentos.push(delta);
        }

        let mais_dados = documentos.len() > limite as usize;
        documentos.truncate(limite as usize);
        let proximo_cursor = documentos.last().map(|delta| delta.id.to_hex());
        let deltas = documentos
            .into_iter()
            .map(|delta| DeltaRecebido {
                id: delta.id.to_hex(),
                origem: delta.origem,
                recurso: delta.recurso,
                recurso_id: delta.recurso_id,
                operacao: delta.operacao,
                versao: delta.versao,
                dados: delta.dados,
                criado_em: delta.criado_em,
            })
            .collect();

        Ok(ResultadoConsultaDeltas {
            deltas,
            cursor_anterior: consulta.cursor,
            proximo_cursor,
            mais_dados,
        })
    }
}

fn validar_operacao(operacao: &str) -> Result<(), String> {
    if matches!(operacao, "criado" | "atualizado" | "removido") {
        Ok(())
    } else {
        Err("entrada:A operacao precisa ser criado, atualizado ou removido".to_owned())
    }
}

fn validar_dados(dados: &Value) -> Result<(), String> {
    if dados.is_null() {
        return Err("entrada:Os dados do delta nao podem ser nulos".to_owned());
    }
    let tamanho = serde_json::to_vec(dados)
        .map_err(|_| "entrada:Os dados do delta nao puderam ser serializados".to_owned())?
        .len();
    if tamanho > TAMANHO_MAXIMO_DADOS {
        return Err("entrada:Os dados do delta ultrapassam 24 KiB".to_owned());
    }
    Ok(())
}

fn validar_idempotencia(chave: &str) -> Result<(), String> {
    if chave.trim().is_empty() || chave.len() > 128 {
        Err("entrada:A chave de idempotencia precisa ter entre 1 e 128 caracteres".to_owned())
    } else {
        Ok(())
    }
}

fn validar_nome(valor: &str, campo: &str) -> Result<(), String> {
    if valor.is_empty()
        || valor.len() > 128
        || !valor
            .bytes()
            .all(|caractere| caractere.is_ascii_alphanumeric() || caractere == b'.' || caractere == b'_' || caractere == b'-')
    {
        return Err(format!("entrada:O campo {campo} possui formato invalido"));
    }
    Ok(())
}

fn validar_cursor(valor: &str) -> Result<ObjectId, String> {
    ObjectId::parse_str(valor).map_err(|_| "entrada:O cursor informado possui formato invalido".to_owned())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn aceita_nomes_de_recurso_validos() {
        assert!(validar_nome("acta.tarefa", "recurso").is_ok());
        assert!(validar_nome("vault.arquivo", "recurso").is_ok());
    }

    #[test]
    fn rejeita_nomes_de_recurso_invalidos() {
        assert!(validar_nome("", "recurso").is_err());
        assert!(validar_nome("acta/tarefa", "recurso").is_err());
        assert!(validar_nome("recurso com espaco", "recurso").is_err());
    }

    #[test]
    fn aceita_operacoes_de_delta_validas() {
        assert!(validar_operacao("criado").is_ok());
        assert!(validar_operacao("atualizado").is_ok());
        assert!(validar_operacao("removido").is_ok());
        assert!(validar_operacao("excluido").is_err());
    }

    #[test]
    fn rejeita_dados_nulos_ou_grandes() {
        assert!(validar_dados(&Value::Null).is_err());
        assert!(validar_dados(&serde_json::json!({"titulo": "valido"})).is_ok());
        assert!(validar_dados(&Value::String("x".repeat(TAMANHO_MAXIMO_DADOS))).is_err());
    }

    #[test]
    fn valida_chave_de_idempotencia() {
        assert!(validar_idempotencia("operacao-123").is_ok());
        assert!(validar_idempotencia("").is_err());
        assert!(validar_idempotencia(&"x".repeat(129)).is_err());
    }

    #[test]
    fn valida_cursor_object_id() {
        assert!(validar_cursor("507f1f77bcf86cd799439011").is_ok());
        assert!(validar_cursor("cursor-invalido").is_err());
    }
}

#[cfg(test)]
mod testes_integracao {
    use super::*;
    use uuid::Uuid;

    fn criar_delta(recurso_id: &str, versao: u64, chave: &str) -> NovoDelta {
        NovoDelta {
            recurso: "acta.tarefa".to_owned(),
            recurso_id: recurso_id.to_owned(),
            operacao: "atualizado".to_owned(),
            versao,
            dados: serde_json::json!({"titulo": "Tarefa de teste", "concluida": false}),
            destinatario: None,
            chave_idempotencia: chave.to_owned(),
            validade_segundos: Some(3600),
        }
    }

    #[tokio::test]
    #[ignore = "requer MONGODB_URI_TESTE apontando para um banco de testes descartavel"]
    async fn sincronizacao_isola_contas_e_pagina_deltas() {
        let uri = std::env::var("MONGODB_URI_TESTE").expect("Configure MONGODB_URI_TESTE");
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_sync_{}", Uuid::new_v4().simple());
        let servico = ServicoSincronizacao::conectar(&cliente, &banco_nome).await.unwrap();

        assert_eq!(servico.inscrever("chrona", vec!["acta.tarefa".to_owned()]).await.unwrap(), 1);

        let primeiro = servico.publicar("acta", "conta-1", criar_delta("tarefa-1", 1, "operacao-1")).await.unwrap();
        let repetido = servico.publicar("acta", "conta-1", criar_delta("tarefa-1", 1, "operacao-1")).await.unwrap();
        assert!(repetido.repetido);
        assert_eq!(primeiro.id_delta, repetido.id_delta);

        servico.publicar("acta", "conta-1", criar_delta("tarefa-2", 2, "operacao-2")).await.unwrap();
        servico.publicar("acta", "conta-1", criar_delta("tarefa-3", 3, "operacao-3")).await.unwrap();

        let pagina_um = servico
            .consultar("chrona", "conta-1", ConsultaDeltas { cursor: None, limite: Some(1) })
            .await
            .unwrap();
        assert_eq!(pagina_um.deltas.len(), 1);
        assert!(pagina_um.mais_dados);
        let cursor_um = pagina_um.proximo_cursor.unwrap();

        let pagina_dois = servico
            .consultar(
                "chrona",
                "conta-1",
                ConsultaDeltas {
                    cursor: Some(cursor_um),
                    limite: Some(1),
                },
            )
            .await
            .unwrap();
        assert_eq!(pagina_dois.deltas.len(), 1);
        assert!(pagina_dois.mais_dados);

        let pagina_tres = servico
            .consultar(
                "chrona",
                "conta-1",
                ConsultaDeltas {
                    cursor: pagina_dois.proximo_cursor,
                    limite: Some(1),
                },
            )
            .await
            .unwrap();
        assert_eq!(pagina_tres.deltas.len(), 1);
        assert!(!pagina_tres.mais_dados);

        let outra_conta = servico
            .consultar(
                "chrona",
                "conta-2",
                ConsultaDeltas {
                    cursor: None,
                    limite: Some(10),
                },
            )
            .await
            .unwrap();
        assert!(outra_conta.deltas.is_empty());

        let outro_aplicativo = servico
            .consultar(
                "klash",
                "conta-1",
                ConsultaDeltas {
                    cursor: None,
                    limite: Some(10),
                },
            )
            .await
            .unwrap();
        assert!(outro_aplicativo.deltas.is_empty());

        cliente.database(&banco_nome).drop().await.unwrap();
    }
}
