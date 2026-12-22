//! Persistencia idempotente, auditavel e duravel dos manifestos confirmados pelo Omega.

use std::sync::Arc;

use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::IndexOptions;
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone)]
pub struct ServicoArmazenamento {
    commits: Collection<Document>,
    referencias: Collection<Document>,
    referencias_meta: Collection<Document>,
    eventos: Collection<Document>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct PedidoCommitOmega {
    pub account_id: String,
    pub idempotency_key: String,
    pub manifest_hash: String,
    pub manifest: Value,
    pub created_at_unix: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResultadoCommitOmega {
    pub confirmado: bool,
    pub repetido: bool,
    pub idempotency_key: String,
    pub manifest_hash: String,
}

impl ServicoArmazenamento {
    pub async fn conectar(cliente: &Client, banco_nome: &str) -> Result<Arc<Self>, String> {
        let banco = cliente.database(banco_nome);
        let commits = banco.collection::<Document>("commits_omega");
        let referencias = banco.collection::<Document>("omega_referencias");
        let referencias_meta = banco.collection::<Document>("omega_referencias_meta");
        let eventos = banco.collection::<Document>("omega_referencias_eventos");
        let indice_eventos = IndexModel::builder()
            .keys(doc! { "account_id": 1, "file_id": 1, "updated_at_unix": 1, "idempotency_key": 1 })
            .options(IndexOptions::builder().name("omega_eventos_ordem".to_owned()).build())
            .build();
        eventos
            .create_index(indice_eventos)
            .await
            .map_err(|erro| format!("Falha ao preparar historico de referencias Omega: {erro}"))?;
        let indice = IndexModel::builder()
            .keys(doc! { "account_id": 1, "idempotency_key": 1 })
            .options(IndexOptions::builder().unique(true).name("omega_commit_idempotencia".to_owned()).build())
            .build();
        commits
            .create_index(indice)
            .await
            .map_err(|erro| format!("Falha ao preparar idempotencia dos commits Omega: {erro}"))?;
        let indice_referencias = IndexModel::builder()
            .keys(doc! { "account_id": 1, "file_id": 1 })
            .options(IndexOptions::builder().unique(true).name("omega_referencia_arquivo".to_owned()).build())
            .build();
        referencias
            .create_index(indice_referencias)
            .await
            .map_err(|erro| format!("Falha ao preparar referencias logicas Omega: {erro}"))?;
        let servico = Arc::new(Self {
            commits,
            referencias,
            referencias_meta,
            eventos,
        });
        servico.reconstruir_referencias().await?;
        Ok(servico)
    }

    async fn reconstruir_referencias(&self) -> Result<(), String> {
        use futures_util::TryStreamExt;

        let migracao = self
            .referencias_meta
            .find_one(doc! { "_id": "eventos_v1" })
            .await
            .map_err(|_| "Falha ao consultar migracao do historico Omega".to_owned())?;

        if migracao.is_none() {
            let mut referencias_legadas = self
                .referencias
                .find(doc! {})
                .await
                .map_err(|_| "Falha ao ler referencias legadas Omega".to_owned())?;
            let mut snapshots = Vec::new();
            while let Some(documento) = referencias_legadas
                .try_next()
                .await
                .map_err(|_| "Falha ao percorrer referencias legadas Omega".to_owned())?
            {
                snapshots.push(documento);
            }

            let mut commits = self
                .commits
                .find(doc! {})
                .await
                .map_err(|_| "Falha ao ler commits para migracao Omega".to_owned())?;
            while let Some(documento) = commits
                .try_next()
                .await
                .map_err(|_| "Falha ao percorrer commits para migracao Omega".to_owned())?
            {
                let account_id = documento.get_str("account_id").map_err(|_| "Commit Omega sem account_id".to_owned())?;
                let idempotency_key = documento
                    .get_str("idempotency_key")
                    .map_err(|_| "Commit Omega sem idempotency_key".to_owned())?;
                let manifest_hash = documento.get_str("manifest_hash").map_err(|_| "Commit Omega sem manifest_hash".to_owned())?;
                let manifest = documento.get_document("manifest").map_err(|_| "Commit Omega sem manifesto".to_owned())?;
                let timestamp = documento
                    .get_i64("created_at_unix")
                    .map_err(|_| "Commit Omega sem created_at_unix".to_owned())?;
                let valor = serde_json::to_value(manifest).map_err(|_| "Manifesto MongoDB invalido".to_owned())?;
                self.registrar_evento_manifesto(
                    account_id,
                    idempotency_key,
                    manifest_hash,
                    &valor,
                    u64::try_from(timestamp).map_err(|_| "Data de commit negativa".to_owned())?,
                )
                .await?;
            }

            for documento in snapshots {
                let account_id = documento.get_str("account_id").map_err(|_| "Referencia legada sem account_id".to_owned())?;
                let file_id = documento.get_str("file_id").map_err(|_| "Referencia legada sem file_id".to_owned())?;
                let idempotency_key = documento
                    .get_str("idempotency_key")
                    .map_err(|_| "Referencia legada sem idempotency_key".to_owned())?;
                let timestamp = documento.get_i64("updated_at_unix").map_err(|_| "Referencia legada sem versao".to_owned())?;
                let cas_ids = documento.get_array("cas_ids").map_err(|_| "Referencia legada sem CAS".to_owned())?;
                let cas_ids = cas_ids
                    .iter()
                    .map(|valor| valor.as_str().map(str::to_owned).ok_or_else(|| "CAS invalido em referencia legada".to_owned()))
                    .collect::<Result<Vec<_>, _>>()?;
                let deleted = documento.get_bool("deleted").unwrap_or(false);
                let manifest_hash = documento.get_str("manifest_hash").unwrap_or("");
                let event_id = format!("legacy:{}:{}:{}:{}", account_id, file_id, timestamp, idempotency_key);
                self.registrar_evento_documento(doc! {
                    "_id": event_id,
                    "account_id": account_id,
                    "file_id": file_id,
                    "idempotency_key": idempotency_key,
                    "manifest_hash": manifest_hash,
                    "cas_ids": cas_ids,
                    "updated_at_unix": timestamp,
                    "deleted": deleted
                })
                .await?;
            }

            self.referencias_meta
                .insert_one(doc! { "_id": "eventos_v1", "schema_version": 1 })
                .await
                .map_err(|_| "Falha ao concluir migracao do historico Omega".to_owned())?;
        }

        let mut eventos = self
            .eventos
            .find(doc! {})
            .sort(doc! { "updated_at_unix": 1, "idempotency_key": 1, "_id": 1 })
            .await
            .map_err(|_| "Falha ao ler historico de referencias Omega".to_owned())?;
        while let Some(evento) = eventos
            .try_next()
            .await
            .map_err(|_| "Falha ao percorrer historico de referencias Omega".to_owned())?
        {
            let account_id = evento.get_str("account_id").map_err(|_| "Evento Omega sem account_id".to_owned())?;
            let file_id = evento.get_str("file_id").map_err(|_| "Evento Omega sem file_id".to_owned())?;
            let idempotency_key = evento.get_str("idempotency_key").unwrap_or("");
            let timestamp = evento.get_i64("updated_at_unix")
                .map_err(|_| "Evento Omega sem versao".to_owned())?;
            let filtro = doc! {
                "account_id": account_id,
                "file_id": file_id,
                "$or": [
                    { "updated_at_unix": { "$lt": timestamp } },
                    {
                        "updated_at_unix": timestamp,
                        "idempotency_key": { "$lte": idempotency_key }
                    }
                ]
            };
            let atualizacao = doc! { "$set": {
                "account_id": account_id,
                "file_id": file_id,
                "idempotency_key": idempotency_key,
                "manifest_hash": evento.get_str("manifest_hash").unwrap_or(""),
                "cas_ids": evento.get_array("cas_ids").cloned().unwrap_or_default(),
                "updated_at_unix": timestamp,
                "deleted": evento.get_bool("deleted").unwrap_or(false)
            }};
            match self.referencias.update_one(filtro, atualizacao).upsert(true).await {
                Ok(_) => {}
                Err(erro) if erro.to_string().contains("E11000") => {}
                Err(_) => return Err("Falha ao materializar historico de referencias Omega".to_owned()),
            }
        }
        Ok(())
    }

    async fn registrar_evento_documento(&self, evento: Document) -> Result<(), String> {
        match self.eventos.insert_one(evento).await {
            Ok(_) => Ok(()),
            Err(erro) if erro.to_string().contains("E11000") => Ok(()),
            Err(_) => Err("Falha ao persistir evento duravel de referencia Omega".to_owned()),
        }
    }

    async fn registrar_evento_manifesto(
        &self,
        account_id: &str,
        idempotency_key: &str,
        manifest_hash: &str,
        manifest: &Value,
        created_at_unix: u64,
    ) -> Result<(), String> {
        let file_id = manifest
            .get("file_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty() && value.len() <= 128)
            .ok_or_else(|| "entrada:file_id invalido para referencia logica".to_owned())?;
        let chunks = manifest
            .get("chunks")
            .and_then(Value::as_array)
            .ok_or_else(|| "entrada:chunks invalido para referencia logica".to_owned())?;
        let mut cas_ids = std::collections::BTreeSet::new();
        for chunk in chunks {
            let cas = chunk
                .get("cas_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "entrada:cas_id ausente no manifesto".to_owned())?;
            if cas.len() != 64 || !cas.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err("entrada:cas_id invalido no manifesto".to_owned());
            }
            cas_ids.insert(cas.to_ascii_lowercase());
        }
        let timestamp = i64::try_from(created_at_unix).map_err(|_| "entrada:Data do commit excede o limite suportado".to_owned())?;
        let event_id = format!("commit:{}:{}", account_id, idempotency_key);
        self.registrar_evento_documento(doc! {
            "_id": event_id,
            "account_id": account_id,
            "file_id": file_id,
            "idempotency_key": idempotency_key,
            "manifest_hash": manifest_hash,
            "cas_ids": cas_ids.into_iter().collect::<Vec<_>>(),
            "updated_at_unix": timestamp,
            "deleted": false
        })
        .await
    }

    async fn atualizar_referencia(
        &self,
        account_id: &str,
        idempotency_key: &str,
        manifest_hash: &str,
        manifest: &Value,
        created_at_unix: u64,
    ) -> Result<(), String> {
        let file_id = manifest
            .get("file_id")
            .and_then(Value::as_str)
            .filter(|value| !value.trim().is_empty() && value.len() <= 128)
            .ok_or_else(|| "entrada:file_id invalido para referencia logica".to_owned())?;
        let chunks = manifest
            .get("chunks")
            .and_then(Value::as_array)
            .ok_or_else(|| "entrada:chunks invalido para referencia logica".to_owned())?;
        let mut cas_ids = std::collections::BTreeSet::new();
        for chunk in chunks {
            let cas = chunk
                .get("cas_id")
                .and_then(Value::as_str)
                .ok_or_else(|| "entrada:cas_id ausente no manifesto".to_owned())?;
            if cas.len() != 64 || !cas.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return Err("entrada:cas_id invalido no manifesto".to_owned());
            }
            cas_ids.insert(cas.to_ascii_lowercase());
        }
        self.registrar_evento_manifesto(account_id, idempotency_key, manifest_hash, manifest, created_at_unix)
            .await?;
        let timestamp = i64::try_from(created_at_unix).map_err(|_| "entrada:Data do commit excede o limite suportado".to_owned())?;
        let filtro = doc! {
            "account_id": account_id,
            "file_id": file_id,
            "$or": [
                { "updated_at_unix": { "$lt": timestamp } },
                {
                    "updated_at_unix": timestamp,
                    "idempotency_key": { "$lte": idempotency_key }
                }
            ]
        };
        let atualizacao = doc! {
            "$set": {
                "account_id": account_id,
                "file_id": file_id,
                "idempotency_key": idempotency_key,
                "manifest_hash": manifest_hash,
                "cas_ids": cas_ids.into_iter().collect::<Vec<_>>(),
                "updated_at_unix": timestamp,
                "deleted": false
            }
        };
        match self.referencias.update_one(filtro, atualizacao).upsert(true).await {
            Ok(_) => Ok(()),
            Err(error) if error.to_string().contains("E11000") => Ok(()),
            Err(_) => Err("Falha ao atualizar referencias logicas Omega".to_owned()),
        }
    }

    pub async fn remover_referencia(&self, account_id: &str, file_id: &str) -> Result<(), String> {
        if account_id.trim().is_empty() || account_id.len() > 256 || file_id.trim().is_empty() || file_id.len() > 128 {
            return Err("entrada:account_id ou file_id invalido".to_owned());
        }

        for _ in 0..16 {
            let existente = self
                .referencias
                .find_one(doc! { "account_id": account_id, "file_id": file_id })
                .await
                .map_err(|_| "Falha ao consultar referencia logica Omega".to_owned())?;

            let filtro = if let Some(documento) = &existente {
                let versao = documento
                    .get_i64("updated_at_unix")
                    .map_err(|_| "Referencia logica sem versao consistente".to_owned())?;
                let chave = documento
                    .get_str("idempotency_key")
                    .map_err(|_| "Referencia logica sem chave consistente".to_owned())?;
                doc! {
                    "account_id": account_id,
                    "file_id": file_id,
                    "updated_at_unix": versao,
                    "idempotency_key": chave
                }
            } else {
                doc! { "account_id": account_id, "file_id": file_id }
            };

            let agora = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| "Falha ao obter horario para tombstone".to_owned())?
                .as_secs();
            let ultima_atualizacao = existente
                .as_ref()
                .and_then(|documento| documento.get_i64("updated_at_unix").ok())
                .unwrap_or(0)
                .max(0) as u64;
            let timestamp = agora.max(ultima_atualizacao.saturating_add(1));
            let tombstone_key = format!("delete-{}", uuid::Uuid::new_v4());
            self.registrar_evento_documento(doc! {
                "_id": format!("delete:{}:{}:{}", account_id, file_id, tombstone_key),
                "account_id": account_id,
                "file_id": file_id,
                "idempotency_key": &tombstone_key,
                "manifest_hash": "",
                "cas_ids": [],
                "updated_at_unix": i64::try_from(timestamp)
                    .map_err(|_| "Horario invalido".to_owned())?,
                "deleted": true
            })
            .await?;
            let atualizacao = doc! {
                "$set": {
                    "account_id": account_id,
                    "file_id": file_id,
                    "idempotency_key": tombstone_key,
                    "manifest_hash": "",
                    "cas_ids": [],
                    "updated_at_unix": i64::try_from(timestamp)
                        .map_err(|_| "Horario invalido".to_owned())?,
                    "deleted": true
                }
            };

            match self.referencias.update_one(filtro, atualizacao).upsert(true).await {
                Ok(resultado) if resultado.matched_count == 1 || resultado.upserted_id.is_some() => {
                    return Ok(());
                }
                Ok(_) => continue,
                Err(erro) if erro.to_string().contains("E11000") => continue,
                Err(_) => return Err("Falha ao remover referencia logica Omega".to_owned()),
            }
        }

        Err("Conflito concorrente ao remover referencia logica Omega".to_owned())
    }

    pub async fn verificar_referencias_lote(&self, account_id: &str, cas_ids: &[String]) -> Result<Vec<String>, String> {
        use futures_util::TryStreamExt;
        use std::collections::BTreeSet;

        if account_id.trim().is_empty() || account_id.len() > 256 {
            return Err("entrada:account_id invalido".to_owned());
        }
        if cas_ids.is_empty() || cas_ids.len() > 256 {
            return Err("entrada:o lote deve conter de 1 a 256 identificadores CAS".to_owned());
        }
        if cas_ids.iter().any(|cas| cas.len() != 64 || !cas.bytes().all(|byte| byte.is_ascii_hexdigit())) {
            return Err("entrada:identificador CAS invalido".to_owned());
        }
        let valores = cas_ids.iter().map(|cas| cas.to_ascii_lowercase()).collect::<Vec<_>>();
        let filtro = doc! {
            "account_id": account_id,
            "deleted": { "$ne": true },
            "cas_ids": { "$in": &valores }
        };
        let mut cursor = self
            .referencias
            .find(filtro)
            .projection(doc! { "_id": 0, "cas_ids": 1 })
            .await
            .map_err(|_| "Falha ao consultar referencias de armazenamento".to_owned())?;
        let mut referenciados = BTreeSet::new();
        while let Some(documento) = cursor
            .try_next()
            .await
            .map_err(|_| "Falha ao percorrer referencias de armazenamento".to_owned())?
        {
            if let Ok(chunks) = documento.get_array("cas_ids") {
                for chunk in chunks {
                    if let Some(cas) = chunk.as_str() {
                        let normalizado = cas.to_ascii_lowercase();
                        if valores.iter().any(|solicitado| solicitado == &normalizado) {
                            referenciados.insert(normalizado);
                        }
                    }
                }
            }
        }
        Ok(referenciados.into_iter().collect())
    }

    pub async fn confirmar(&self, pedido: PedidoCommitOmega) -> Result<ResultadoCommitOmega, String> {
        validar_pedido(&pedido)?;
        let filtro = doc! {
            "account_id": &pedido.account_id,
            "idempotency_key": &pedido.idempotency_key
        };
        if let Some(existente) = self
            .commits
            .find_one(filtro.clone())
            .await
            .map_err(|_| "Falha ao consultar commit Omega".to_owned())?
        {
            let resultado = resultado_existente(&pedido, &existente)?;
            self.atualizar_referencia(
                &pedido.account_id,
                &pedido.idempotency_key,
                &pedido.manifest_hash,
                &pedido.manifest,
                pedido.created_at_unix,
            )
            .await?;
            return Ok(resultado);
        }

        let manifest = mongodb::bson::to_bson(&pedido.manifest).map_err(|_| "entrada:Manifesto nao pode ser convertido para BSON".to_owned())?;
        let criado_em = i64::try_from(pedido.created_at_unix).map_err(|_| "entrada:Data do commit excede o limite suportado".to_owned())?;
        let documento = doc! {
            "account_id": &pedido.account_id,
            "idempotency_key": &pedido.idempotency_key,
            "manifest_hash": &pedido.manifest_hash,
            "manifest": manifest,
            "created_at_unix": criado_em,
            "created_at": DateTime::from_millis(criado_em.saturating_mul(1000))
        };

        match self.commits.insert_one(documento).await {
            Ok(_) => {
                self.atualizar_referencia(
                    &pedido.account_id,
                    &pedido.idempotency_key,
                    &pedido.manifest_hash,
                    &pedido.manifest,
                    pedido.created_at_unix,
                )
                .await?;
                Ok(ResultadoCommitOmega {
                    confirmado: true,
                    repetido: false,
                    idempotency_key: pedido.idempotency_key,
                    manifest_hash: pedido.manifest_hash,
                })
            }
            Err(erro) if erro.to_string().contains("E11000") => {
                let existente = self
                    .commits
                    .find_one(filtro)
                    .await
                    .map_err(|_| "Falha ao recuperar commit Omega concorrente".to_owned())?
                    .ok_or_else(|| "Falha ao recuperar commit Omega concorrente".to_owned())?;
                let resultado = resultado_existente(&pedido, &existente)?;
                self.atualizar_referencia(
                    &pedido.account_id,
                    &pedido.idempotency_key,
                    &pedido.manifest_hash,
                    &pedido.manifest,
                    pedido.created_at_unix,
                )
                .await?;
                Ok(resultado)
            }
            Err(_) => Err("Falha ao persistir commit Omega".to_owned()),
        }
    }
}

pub(crate) fn serializar_manifesto_canonico(manifest: &Value) -> Result<Vec<u8>, String> {
    let canonical = canonicalizar_json(manifest);
    serde_json::to_vec(&canonical).map_err(|_| "entrada:manifest invalido".to_owned())
}

fn canonicalizar_json(value: &Value) -> Value {
    match value {
        Value::Object(object) => {
            let mut keys = object.keys().collect::<Vec<_>>();
            keys.sort_unstable();
            let mut canonical = serde_json::Map::new();
            for key in keys {
                canonical.insert(key.clone(), canonicalizar_json(&object[key]));
            }
            Value::Object(canonical)
        }
        Value::Array(values) => Value::Array(values.iter().map(canonicalizar_json).collect()),
        value => value.clone(),
    }
}

fn validar_pedido(pedido: &PedidoCommitOmega) -> Result<(), String> {
    if pedido.account_id.trim().is_empty() || pedido.account_id.len() > 256 {
        return Err("entrada:account_id invalido".to_owned());
    }
    if !(16..=128).contains(&pedido.idempotency_key.len())
        || !pedido
            .idempotency_key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'))
    {
        return Err("entrada:idempotency_key invalida".to_owned());
    }
    if pedido.manifest_hash.len() != 64 || !pedido.manifest_hash.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return Err("entrada:manifest_hash invalido".to_owned());
    }
    if !pedido.manifest.is_object() {
        return Err("entrada:manifest precisa ser um objeto JSON".to_owned());
    }
    let serializado = serializar_manifesto_canonico(&pedido.manifest)?;
    if serializado.len() > 4 * 1024 * 1024 {
        return Err("entrada:manifest excede 4 MiB".to_owned());
    }
    let hash_calculado = blake3::hash(&serializado).to_hex().to_string();
    if hash_calculado != pedido.manifest_hash.to_ascii_lowercase() {
        return Err("entrada:manifest_hash nao corresponde ao manifesto".to_owned());
    }
    Ok(())
}

fn resultado_existente(pedido: &PedidoCommitOmega, existente: &Document) -> Result<ResultadoCommitOmega, String> {
    let hash = existente
        .get_str("manifest_hash")
        .map_err(|_| "Registro de commit Omega inconsistente".to_owned())?;
    if hash != pedido.manifest_hash {
        return Err("conflito:Idempotency-Key ja utilizado com outro manifesto".to_owned());
    }
    Ok(ResultadoCommitOmega {
        confirmado: true,
        repetido: true,
        idempotency_key: pedido.idempotency_key.clone(),
        manifest_hash: pedido.manifest_hash.clone(),
    })
}

#[cfg(test)]
mod testes {
    use super::{PedidoCommitOmega, resultado_existente, serializar_manifesto_canonico, validar_pedido};
    use mongodb::bson::doc;
    use serde_json::json;

    fn pedido() -> PedidoCommitOmega {
        let manifest = json!({"file_id":"arquivo-1","chunks":[]});
        let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
        PedidoCommitOmega {
            account_id: "conta-teste".to_owned(),
            idempotency_key: "omega-commit-chave-0001".to_owned(),
            manifest_hash,
            manifest,
            created_at_unix: 1_800_000_000,
        }
    }

    #[test]
    fn serializa_manifesto_com_o_mesmo_vetor_canonico_do_omega() {
        let manifesto = json!({
            "file_id": "arquivo-canonico",
            "file_name": "documento.bin",
            "content_type": "application/octet-stream",
            "size": 7,
            "chunks": [{
                "cas_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "offset": 0,
                "length": 7
            }]
        });
        assert_eq!(
            serializar_manifesto_canonico(&manifesto).unwrap(),
            br#"{"chunks":[{"cas_id":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa","length":7,"offset":0}],"content_type":"application/octet-stream","file_id":"arquivo-canonico","file_name":"documento.bin","size":7}"#
        );
    }

    #[test]
    fn valida_pedido_de_commit() {
        assert!(validar_pedido(&pedido()).is_ok());
    }

    #[test]
    fn rejeita_chave_de_idempotencia_curta() {
        let mut valor = pedido();
        valor.idempotency_key = "curta".to_owned();
        assert!(validar_pedido(&valor).is_err());
    }

    #[test]
    fn rejeita_hash_de_manifesto_invalido() {
        let mut valor = pedido();
        valor.manifest_hash = "xyz".to_owned();
        assert!(validar_pedido(&valor).is_err());
    }

    #[test]
    fn rejeita_hash_que_nao_corresponde_ao_manifesto() {
        let mut valor = pedido();
        valor.manifest_hash = "b".repeat(64);
        assert!(validar_pedido(&valor).is_err());
    }

    #[test]
    fn rejeita_manifesto_que_nao_e_objeto() {
        let mut valor = pedido();
        valor.manifest = json!([]);
        assert!(validar_pedido(&valor).is_err());
    }

    #[test]
    fn confirma_repeticao_com_mesmo_hash() {
        let valor = pedido();
        let existente = doc! { "manifest_hash": &valor.manifest_hash };
        let resultado = resultado_existente(&valor, &existente).unwrap();
        assert!(resultado.confirmado);
        assert!(resultado.repetido);
    }

    #[test]
    fn rejeita_reutilizacao_de_chave_com_hash_diferente() {
        let valor = pedido();
        let existente = doc! { "manifest_hash": "b".repeat(64) };
        assert!(resultado_existente(&valor, &existente).is_err());
    }

    #[test]
    fn rejeita_account_id_vazio() {
        let mut valor = pedido();
        valor.account_id = " ".to_owned();
        assert!(validar_pedido(&valor).is_err());
    }
}
#[cfg(test)]
mod testes_integracao {
    use super::{PedidoCommitOmega, ServicoArmazenamento, serializar_manifesto_canonico};
    use mongodb::Client;
    use serde_json::json;

    #[tokio::test]
    #[ignore = "Executado pela CI com MongoDB descartavel"]
    async fn persiste_commit_mongo_idempotente_e_rejeita_colisao() {
        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_ci_{}", uuid::Uuid::new_v4());
        let banco = cliente.database(&banco_nome);
        let cas_legado = "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
        banco
            .collection::<mongodb::bson::Document>("omega_referencias")
            .insert_one(mongodb::bson::doc! {
                "account_id": "conta-legada",
                "file_id": "arquivo-legado",
                "idempotency_key": "delete-legado-0001",
                "manifest_hash": "",
                "cas_ids": [cas_legado],
                "updated_at_unix": 1_800_000_000_i64,
                "deleted": true
            })
            .await
            .unwrap();
        banco
            .collection::<mongodb::bson::Document>("omega_referencias_meta")
            .insert_one(mongodb::bson::doc! { "_id": "reconstrucao_v1" })
            .await
            .unwrap();
        let servico = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let legado = servico.verificar_referencias_lote("conta-legada", &[cas_legado.to_owned()]).await.unwrap();
        assert!(legado.is_empty());
        let manifest = json!({
            "file_id": "arquivo-integracao",
            "file_name": "integracao.bin",
            "content_type": "application/octet-stream",
            "size": 9,
            "chunks": [{
                "cas_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
                "offset": 0,
                "length": 9
            }]
        });
        let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
        let pedido = PedidoCommitOmega {
            account_id: "conta-integracao".to_owned(),
            idempotency_key: "omega-integracao-chave-0001".to_owned(),
            manifest_hash,
            manifest,
            created_at_unix: 1_800_000_000,
        };

        let primeiro = servico.confirmar(pedido.clone()).await.unwrap();
        let repetido = servico.confirmar(pedido.clone()).await.unwrap();
        assert!(primeiro.confirmado);
        assert!(!primeiro.repetido);
        assert!(repetido.confirmado);
        assert!(repetido.repetido);
        let referenciados = servico
            .verificar_referencias_lote(
                "conta-integracao",
                &[
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            referenciados,
            vec!["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned()]
        );
        let novo_manifest = json!({
            "file_id": "arquivo-integracao",
            "file_name": "integracao.bin",
            "content_type": "application/octet-stream",
            "size": 10,
            "chunks": [{
                "cas_id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
                "offset": 0,
                "length": 10
            }]
        });
        let novo_pedido = PedidoCommitOmega {
            account_id: "conta-integracao".to_owned(),
            idempotency_key: "omega-integracao-chave-0002".to_owned(),
            manifest_hash: blake3::hash(&serializar_manifesto_canonico(&novo_manifest).unwrap()).to_hex().to_string(),
            manifest: novo_manifest,
            created_at_unix: 1_800_000_001,
        };
        servico.confirmar(novo_pedido).await.unwrap();
        let referencias_atuais = servico
            .verificar_referencias_lote(
                "conta-integracao",
                &[
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            referencias_atuais,
            vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()]
        );
        servico.remover_referencia("conta-integracao", "arquivo-integracao").await.unwrap();
        let removidas = servico
            .verificar_referencias_lote(
                "conta-integracao",
                &["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()],
            )
            .await
            .unwrap();
        assert!(removidas.is_empty());

        let agora = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
        let manifesto_inicial = json!({
            "file_id": "arquivo-concorrente",
            "chunks": [{
                "cas_id": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc"
            }]
        });
        let pedido_inicial = PedidoCommitOmega {
            account_id: "conta-integracao".to_owned(),
            idempotency_key: "omega-concorrencia-inicial-0001".to_owned(),
            manifest_hash: blake3::hash(&serializar_manifesto_canonico(&manifesto_inicial).unwrap()).to_hex().to_string(),
            manifest: manifesto_inicial,
            created_at_unix: agora.saturating_sub(20),
        };
        servico.confirmar(pedido_inicial).await.unwrap();
        let manifesto_atualizado = json!({
            "file_id": "arquivo-concorrente",
            "chunks": [{
                "cas_id": "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd"
            }]
        });
        let pedido_atualizado = PedidoCommitOmega {
            account_id: "conta-integracao".to_owned(),
            idempotency_key: "omega-concorrencia-atualizacao-0002".to_owned(),
            manifest_hash: blake3::hash(&serializar_manifesto_canonico(&manifesto_atualizado).unwrap())
                .to_hex()
                .to_string(),
            manifest: manifesto_atualizado,
            created_at_unix: agora.saturating_sub(1),
        };
        let (atualizacao, remocao) = tokio::join!(
            servico.confirmar(pedido_atualizado),
            servico.remover_referencia("conta-integracao", "arquivo-concorrente")
        );
        atualizacao.unwrap();
        remocao.unwrap();
        let apos_concorrencia = servico
            .verificar_referencias_lote(
                "conta-integracao",
                &["dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd".to_owned()],
            )
            .await
            .unwrap();
        assert!(apos_concorrencia.is_empty());

        cliente
            .database(&banco_nome)
            .collection::<mongodb::bson::Document>("omega_referencias_meta")
            .delete_one(mongodb::bson::doc! { "_id": "reconstrucao_v1" })
            .await
            .unwrap();
        cliente
            .database(&banco_nome)
            .collection::<mongodb::bson::Document>("omega_referencias")
            .delete_many(mongodb::bson::doc! {})
            .await
            .unwrap();
        let servico_reaberto = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let apos_recuperacao = servico_reaberto
            .verificar_referencias_lote(
                "conta-integracao",
                &["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()],
            )
            .await
            .unwrap();
        assert!(apos_recuperacao.is_empty());

        let outra_conta = servico
            .verificar_referencias_lote(
                "conta-que-nao-existe",
                &["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned()],
            )
            .await
            .unwrap();
        assert!(outra_conta.is_empty());

        let mut conflito = pedido;
        conflito.manifest = json!({
            "file_id": "arquivo-diferente",
            "file_name": "integracao.bin",
            "content_type": "application/octet-stream",
            "size": 0,
            "chunks": []
        });
        conflito.manifest_hash = blake3::hash(&serializar_manifesto_canonico(&conflito.manifest).unwrap()).to_hex().to_string();
        assert!(servico.confirmar(conflito).await.unwrap_err().contains("conflito:"));

        cliente.database(&banco_nome).drop().await.unwrap();
    }
}
