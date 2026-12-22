//! Persistencia idempotente, auditavel e duravel dos manifestos confirmados pelo Omega.

use std::sync::Arc;

use mongodb::bson::{DateTime, Document, doc};
use mongodb::options::{IndexOptions, ReturnDocument};
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone)]
pub struct ServicoArmazenamento {
    commits: Collection<Document>,
    referencias: Collection<Document>,
    referencias_meta: Collection<Document>,
    eventos: Collection<Document>,
    sequencias: Collection<Document>,
    locks: Collection<Document>,
    operacoes: Arc<tokio::sync::Mutex<()>>,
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
        let sequencias = banco.collection::<Document>("omega_referencias_sequencias");
        let locks = banco.collection::<Document>("omega_locks");
        let indice_eventos = IndexModel::builder()
            .keys(doc! { "account_id": 1, "file_id": 1, "updated_at_unix": 1, "idempotency_key": 1 })
            .options(IndexOptions::builder().name("omega_eventos_ordem".to_owned()).build())
            .build();
        eventos
            .create_index(indice_eventos)
            .await
            .map_err(|erro| format!("Falha ao preparar historico de referencias Omega: {erro}"))?;
        let indice_sequencia = IndexModel::builder()
            .keys(doc! { "sequence": 1 })
            .options(
                IndexOptions::builder()
                    .unique(true)
                    .sparse(true)
                    .name("omega_eventos_sequencia".to_owned())
                    .build(),
            )
            .build();
        eventos
            .create_index(indice_sequencia)
            .await
            .map_err(|erro| format!("Falha ao preparar sequencias dos eventos Omega: {erro}"))?;
        let indice = IndexModel::builder()
            .keys(doc! { "account_id": 1, "idempotency_key": 1 })
            .options(IndexOptions::builder().unique(true).name("omega_commit_idempotencia".to_owned()).build())
            .build();
        commits
            .create_index(indice)
            .await
            .map_err(|erro| format!("Falha ao preparar idempotencia dos commits Omega: {erro}"))?;
        let _ = referencias.drop_index("omega_referencia_arquivo").await;
        let indice_referencias = IndexModel::builder()
            .keys(doc! { "account_id": 1, "file_id": 1, "generation_id": 1 })
            .options(IndexOptions::builder().unique(true).name("omega_referencia_arquivo_geracao".to_owned()).build())
            .build();
        referencias
            .create_index(indice_referencias)
            .await
            .map_err(|erro| format!("Falha ao preparar referencias logicas por geracao Omega: {erro}"))?;
        let servico = Arc::new(Self {
            commits,
            referencias,
            referencias_meta,
            eventos,
            sequencias,
            locks,
            operacoes: Arc::new(tokio::sync::Mutex::new(())),
        });
        servico.reconstruir_referencias().await?;
        Ok(servico)
    }

    async fn adquirir_bloqueio_distribuido(&self) -> Result<String, String> {
        let owner = uuid::Uuid::new_v4().to_string();
        let now = i64::try_from(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_err(|_| "Relogio do sistema invalido para lock Omega".to_owned())?
                .as_secs(),
        )
        .map_err(|_| "Horario excedeu o limite para lock Omega".to_owned())?;
        let resultado = self
            .locks
            .find_one_and_update(
                doc! {
                    "_id": "omega_references",
                    "$or": [
                        { "expires_at_unix": { "$lte": now } },
                        { "expires_at_unix": { "$exists": false } }
                    ]
                },
                doc! { "$set": {
                    "owner_id": &owner,
                    "expires_at_unix": now.saturating_add(900)
                }},
            )
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await;
        match resultado {
            Ok(Some(documento)) if documento.get_str("owner_id").ok() == Some(owner.as_str()) => Ok(owner),
            Ok(_) => Err("Lock distribuido Omega nao foi confirmado".to_owned()),
            Err(erro) if erro.to_string().contains("E11000") => Err("Outra instancia do Alpha Core esta executando uma operacao Omega exclusiva".to_owned()),
            Err(erro) => Err(format!("Falha ao adquirir lock distribuido Omega: {erro}")),
        }
    }

    async fn liberar_bloqueio_distribuido(&self, owner: &str) -> Result<(), String> {
        let resultado = self
            .locks
            .update_one(
                doc! { "_id": "omega_references", "owner_id": owner },
                doc! { "$unset": { "owner_id": "", "expires_at_unix": "" } },
            )
            .await
            .map_err(|erro| format!("Falha ao liberar lock distribuido Omega: {erro}"))?;
        if resultado.matched_count != 1 {
            return Err("Lock distribuido Omega expirou ou mudou de proprietario".to_owned());
        }
        Ok(())
    }

    async fn executar_com_lock_distribuido<T, F>(&self, operacao: F) -> Result<T, String>
    where
        F: std::future::Future<Output = Result<T, String>>,
    {
        let owner = self.adquirir_bloqueio_distribuido().await?;
        let resultado = operacao.await;
        let liberacao = self.liberar_bloqueio_distribuido(&owner).await;
        match (resultado, liberacao) {
            (Ok(valor), Ok(())) => Ok(valor),
            (Err(erro), _) => Err(erro),
            (Ok(_), Err(erro)) => Err(erro),
        }
    }

    async fn geracao_ativa(&self) -> Result<String, String> {
        let metadata = self
            .referencias_meta
            .find_one(doc! { "_id": "eventos_v1" })
            .await
            .map_err(|erro| format!("Falha ao consultar geracao ativa Omega: {erro}"))?
            .ok_or_else(|| "Metadata eventos_v1 ausente; GC bloqueado".to_owned())?;
        let generation = metadata
            .get_str("active_generation")
            .map_err(|_| "active_generation ausente ou invalida; GC bloqueado".to_owned())?;
        if generation.trim().is_empty() {
            return Err("active_generation vazia; GC bloqueado".to_owned());
        }
        let expected_count = metadata
            .get_i64("active_generation_count")
            .map_err(|_| "active_generation_count ausente ou invalido; GC bloqueado".to_owned())?;
        let actual_count = self
            .referencias
            .count_documents(doc! { "generation_id": generation })
            .await
            .map_err(|erro| format!("Falha ao validar contagem da geracao ativa: {erro}"))?;
        if i64::try_from(actual_count).ok() != Some(expected_count) {
            return Err("active_generation inconsistente com a quantidade de referencias materializadas; GC bloqueado".to_owned());
        }
        Ok(generation.to_owned())
    }

    async fn reconstruir_referencias(&self) -> Result<(), String> {
        self.executar_com_lock_distribuido(self.reconstruir_referencias_bloqueado()).await
    }

    async fn reconstruir_referencias_bloqueado(&self) -> Result<(), String> {
        use futures_util::TryStreamExt;

        let migracao = self
            .referencias_meta
            .find_one(doc! { "_id": "eventos_v1" })
            .await
            .map_err(|_| "Falha ao consultar migracao do historico Omega".to_owned())?;

        if migracao.is_none() {
            let eventos_previos = self
                .eventos
                .count_documents(doc! {})
                .await
                .map_err(|_| "Falha ao verificar historico previo para inicializacao do checkpoint Omega".to_owned())?;
            if eventos_previos != 0 {
                return Err(
                    "Historico Omega preexistente sem eventos_v1; inicializacao automatica recusada para evitar aceitar historico sem checkpoint".to_owned(),
                );
            }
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

            let mut eventos_migracao = Vec::new();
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
                let evento = doc! {
                    "_id": event_id.clone(),
                    "account_id": account_id,
                    "file_id": file_id,
                    "idempotency_key": idempotency_key,
                    "manifest_hash": manifest_hash,
                    "cas_ids": cas_ids,
                    "updated_at_unix": timestamp,
                    "deleted": deleted
                };
                eventos_migracao.push((timestamp, 0_u8, event_id, evento));
            }

            let mut commits = self
                .commits
                .find(doc! {})
                .sort(doc! { "created_at_unix": 1, "_id": 1 })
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
                let file_id = valor
                    .get("file_id")
                    .and_then(Value::as_str)
                    .ok_or_else(|| "Commit Omega sem file_id no manifesto".to_owned())?;
                let chunks = valor
                    .get("chunks")
                    .and_then(Value::as_array)
                    .ok_or_else(|| "Commit Omega sem chunks no manifesto".to_owned())?;
                let mut cas_ids = std::collections::BTreeSet::new();
                for chunk in chunks {
                    let cas = chunk
                        .get("cas_id")
                        .and_then(Value::as_str)
                        .ok_or_else(|| "Commit Omega sem CAS no manifesto".to_owned())?;
                    if cas.len() != 64 || !cas.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                        return Err("Commit Omega possui CAS invalido no manifesto".to_owned());
                    }
                    cas_ids.insert(cas.to_ascii_lowercase());
                }
                let event_id = format!("commit:{}:{}", account_id, idempotency_key);
                let ordem = documento.get("_id").map(ToString::to_string).unwrap_or_else(|| event_id.clone());
                let evento = doc! {
                    "_id": event_id,
                    "account_id": account_id,
                    "file_id": file_id,
                    "idempotency_key": idempotency_key,
                    "manifest_hash": manifest_hash,
                    "cas_ids": cas_ids.into_iter().collect::<Vec<_>>(),
                    "updated_at_unix": timestamp,
                    "deleted": false
                };
                eventos_migracao.push((timestamp, 1_u8, ordem, evento));
            }

            eventos_migracao.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
            for (_, _, _, evento) in eventos_migracao {
                self.registrar_evento_documento(evento).await?;
            }

            let (event_count, last_sequence, rolling_hash) = self.calcular_checkpoint_eventos().await?;
            self.referencias_meta
                .insert_one(doc! {
                    "_id": "eventos_v1",
                    "schema_version": 1,
                    "integrity_version": 1_i32,
                    "event_count": event_count,
                    "last_sequence": last_sequence,
                    "rolling_hash": rolling_hash
                })
                .await
                .map_err(|_| "Falha ao concluir migracao do historico Omega".to_owned())?;
        }

        self.validar_checkpoint_eventos().await?;
        self.garantir_sequencias_eventos().await?;
        let sequencias_temporarias = self
            .eventos
            .count_documents(doc! { "sequence": { "$lt": 0 } })
            .await
            .map_err(|_| "Falha ao verificar sequencias temporarias Omega".to_owned())?
            > 0;
        let reordenacao_pendente = self
            .referencias_meta
            .find_one(doc! { "_id": "eventos_v1" })
            .await
            .map_err(|_| "Falha ao consultar estado da reordenacao Omega".to_owned())?
            .and_then(|documento| documento.get_bool("reordering").ok())
            .unwrap_or(false);
        let checkpoint_anterior = self
            .referencias_meta
            .find_one(doc! { "_id": "eventos_v1" })
            .await
            .map_err(|_| "Falha ao consultar checkpoint antes da reconciliacao Omega".to_owned())?
            .ok_or_else(|| "Checkpoint do historico Omega ausente antes da reconciliacao".to_owned())?;
        let (quantidade_anterior, ultima_anterior, hash_anterior) = self.calcular_checkpoint_eventos().await?;
        let quantidade_esperada = checkpoint_anterior.get_i64("event_count").ok();
        let ultima_esperada = checkpoint_anterior.get_i64("last_sequence").ok();
        let hash_esperado = checkpoint_anterior.get_str("rolling_hash").ok().map(str::to_owned);
        let quantidade_defasada = quantidade_esperada.is_some_and(|esperada| esperada > quantidade_anterior);
        if let Some(hash) = hash_esperado.as_deref() {
            let checkpoint_confere = quantidade_esperada == Some(quantidade_anterior) && ultima_esperada == Some(ultima_anterior) && hash == hash_anterior;
            if !checkpoint_confere && !quantidade_defasada && !reordenacao_pendente && !sequencias_temporarias {
                return Err("Historico Omega adulterado ou inconsistente antes da reconciliacao; GC bloqueado".to_owned());
            }
        }
        let mut commits_pendentes = self.commits.find(doc! {}).await.map_err(|_| "Falha ao reconciliar commits Omega".to_owned())?;
        let mut houve_reconciliacao = sequencias_temporarias || reordenacao_pendente;
        while let Some(documento) = commits_pendentes
            .try_next()
            .await
            .map_err(|_| "Falha ao percorrer commits Omega durante reconciliacao".to_owned())?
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
            let event_id = format!("commit:{}:{}", account_id, idempotency_key);
            if self
                .eventos
                .find_one(doc! { "_id": &event_id })
                .await
                .map_err(|_| "Falha ao verificar evento de commit Omega".to_owned())?
                .is_none()
            {
                houve_reconciliacao = true;
            }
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
        self.garantir_sequencias_eventos().await?;
        if houve_reconciliacao {
            self.reordenar_eventos_por_tempo().await?;
            if quantidade_defasada {
                let (quantidade_recuperada, ultima_recuperada, hash_recuperado) = self.calcular_checkpoint_eventos().await?;
                if quantidade_esperada != Some(quantidade_recuperada)
                    || ultima_esperada != Some(ultima_recuperada)
                    || hash_esperado.as_deref() != Some(hash_recuperado.as_str())
                {
                    return Err("Reconstrucao historica Omega nao corresponde ao checkpoint anterior; GC bloqueado".to_owned());
                }
            }
        }
        self.validar_checkpoint_eventos().await?;
        let generation_id = uuid::Uuid::new_v4().to_string();
        let mut eventos = self
            .eventos
            .find(doc! {})
            .sort(doc! { "sequence": 1, "_id": 1 })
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
            let timestamp = evento.get_i64("updated_at_unix").map_err(|_| "Evento Omega sem versao".to_owned())?;
            let sequence = evento.get_i64("sequence").map_err(|_| "Evento Omega sem sequencia".to_owned())?;
            let filtro = doc! {
                "account_id": account_id,
                "file_id": file_id,
                "generation_id": &generation_id,
                "sequence": { "$lt": sequence }
            };
            let atualizacao = doc! { "$set": {
                "account_id": account_id,
                "file_id": file_id,
                "generation_id": &generation_id,
                "idempotency_key": idempotency_key,
                "manifest_hash": evento.get_str("manifest_hash").unwrap_or(""),
                "cas_ids": evento.get_array("cas_ids").cloned().unwrap_or_default(),
                "updated_at_unix": timestamp,
                "sequence": sequence,
                "deleted": evento.get_bool("deleted").unwrap_or(false)
            }};
            match self.referencias.update_one(filtro, atualizacao).upsert(true).await {
                Ok(_) => {}
                Err(erro) if erro.to_string().contains("E11000") => {}
                Err(_) => {
                    return Err("Falha ao materializar historico de referencias Omega".to_owned());
                }
            }
        }
        let generation_count = self
            .referencias
            .count_documents(doc! { "generation_id": &generation_id })
            .await
            .map_err(|erro| format!("Falha ao contar referencias da nova geracao Omega: {erro}"))?;
        let generation_count = i64::try_from(generation_count).map_err(|_| "Quantidade de referencias da geracao excedeu o limite".to_owned())?;
        let publicado = self
            .referencias_meta
            .update_one(
                doc! { "_id": "eventos_v1" },
                doc! { "$set": {
                    "active_generation": &generation_id,
                    "active_generation_count": generation_count
                }},
            )
            .await
            .map_err(|erro| format!("Falha ao publicar geracao de referencias Omega: {erro}"))?;
        if publicado.matched_count != 1 {
            return Err("Checkpoint eventos_v1 ausente ao publicar geracao; GC bloqueado".to_owned());
        }
        Ok(())
    }

    async fn proxima_sequencia(&self) -> Result<i64, String> {
        let documento = self
            .sequencias
            .find_one_and_update(doc! { "_id": "omega_global" }, doc! { "$inc": { "value": 1_i64 } })
            .upsert(true)
            .return_document(ReturnDocument::After)
            .await
            .map_err(|_| "Falha ao reservar sequencia global de referencias Omega".to_owned())?
            .ok_or_else(|| "Sequencia global Omega nao foi retornada".to_owned())?;
        documento.get_i64("value").map_err(|_| "Contador de sequencia Omega inconsistente".to_owned())
    }

    async fn garantir_sequencias_eventos(&self) -> Result<(), String> {
        use futures_util::TryStreamExt;
        let ultimo_existente = self
            .eventos
            .find_one(doc! {})
            .sort(doc! { "sequence": -1 })
            .await
            .map_err(|_| "Falha ao consultar sequencia existente Omega".to_owned())?
            .and_then(|documento| documento.get_i64("sequence").ok())
            .unwrap_or(0);
        self.sequencias
            .update_one(doc! { "_id": "omega_global" }, doc! { "$max": { "value": ultimo_existente } })
            .upsert(true)
            .await
            .map_err(|_| "Falha ao sincronizar contador de sequencias Omega".to_owned())?;
        let mut eventos = self
            .eventos
            .find(doc! { "sequence": { "$exists": false } })
            .sort(doc! { "updated_at_unix": 1, "_id": 1 })
            .await
            .map_err(|_| "Falha ao localizar eventos Omega sem sequencia".to_owned())?;
        while let Some(evento) = eventos
            .try_next()
            .await
            .map_err(|_| "Falha ao percorrer eventos Omega sem sequencia".to_owned())?
        {
            let id = evento.get("_id").cloned().ok_or_else(|| "Evento Omega sem identificador".to_owned())?;
            let sequence = self.proxima_sequencia().await?;
            self.eventos
                .update_one(doc! { "_id": id, "sequence": { "$exists": false } }, doc! { "$set": { "sequence": sequence } })
                .await
                .map_err(|_| "Falha ao versionar evento Omega legado".to_owned())?;
        }
        Ok(())
    }

    async fn calcular_checkpoint_eventos(&self) -> Result<(i64, i64, String), String> {
        use futures_util::TryStreamExt;

        let mut cursor = self
            .eventos
            .find(doc! {})
            .sort(doc! { "sequence": 1, "_id": 1 })
            .await
            .map_err(|_| "Falha ao percorrer eventos para checkpoint Omega".to_owned())?;
        let mut hash_anterior = [0_u8; 32];
        let mut quantidade = 0_i64;
        let mut ultima_sequencia = 0_i64;
        while let Some(evento) = cursor.try_next().await.map_err(|_| "Falha ao ler evento para checkpoint Omega".to_owned())? {
            let sequence = evento.get_i64("sequence").map_err(|_| "Evento Omega sem sequence valida".to_owned())?;
            if sequence <= ultima_sequencia {
                return Err("Historico Omega possui sequencias nao crescentes".to_owned());
            }
            let identificador = evento.get_str("_id").map_err(|_| "Evento Omega sem identificador string".to_owned())?;
            let account_id = evento.get_str("account_id").map_err(|_| "Evento Omega sem account_id".to_owned())?;
            let file_id = evento.get_str("file_id").map_err(|_| "Evento Omega sem file_id".to_owned())?;
            let manifest_hash = evento.get_str("manifest_hash").map_err(|_| "Evento Omega sem manifest_hash".to_owned())?;
            let cas_ids = evento
                .get_array("cas_ids")
                .map_err(|_| "Evento Omega sem cas_ids".to_owned())?
                .iter()
                .map(|valor| valor.as_str().map(str::to_owned).ok_or_else(|| "Evento Omega possui CAS invalido".to_owned()))
                .collect::<Result<Vec<_>, _>>()?;
            let updated_at_unix = evento.get_i64("updated_at_unix").map_err(|_| "Evento Omega sem updated_at_unix".to_owned())?;
            let deleted = evento.get_bool("deleted").map_err(|_| "Evento Omega sem deleted".to_owned())?;
            let conteudo = serde_json::to_vec(&(sequence, identificador, account_id, file_id, manifest_hash, cas_ids, updated_at_unix, deleted))
                .map_err(|_| "Falha ao serializar evento para rolling hash Omega".to_owned())?;
            let mut hasher = blake3::Hasher::new();
            hasher.update(&hash_anterior);
            hasher.update(&conteudo);
            hash_anterior.copy_from_slice(hasher.finalize().as_bytes());
            quantidade = quantidade
                .checked_add(1)
                .ok_or_else(|| "Quantidade de eventos Omega excedeu o limite".to_owned())?;
            ultima_sequencia = sequence;
        }
        Ok((quantidade, ultima_sequencia, hex::encode(hash_anterior)))
    }

    async fn atualizar_checkpoint_eventos(&self, _sequence: i64) -> Result<(), String> {
        let (event_count, last_sequence, rolling_hash) = self.calcular_checkpoint_eventos().await?;
        self.referencias_meta
            .update_one(
                doc! { "_id": "eventos_v1" },
                doc! { "$set": {
                    "event_count": event_count,
                    "last_sequence": last_sequence,
                    "rolling_hash": rolling_hash,
                    "reordering": false
                }},
            )
            .await
            .map_err(|_| "Falha ao atualizar checkpoint criptografico do historico Omega".to_owned())?;
        Ok(())
    }

    async fn validar_checkpoint_eventos(&self) -> Result<(), String> {
        let checkpoint = self
            .referencias_meta
            .find_one(doc! { "_id": "eventos_v1" })
            .await
            .map_err(|_| "Falha ao consultar checkpoint Omega".to_owned())?
            .ok_or_else(|| "Checkpoint do historico Omega ausente; GC bloqueado".to_owned())?;
        let esperado = checkpoint
            .get_i64("event_count")
            .map_err(|_| "Checkpoint eventos_v1 sem event_count valido; GC bloqueado".to_owned())?;
        let ultima_esperada = checkpoint
            .get_i64("last_sequence")
            .map_err(|_| "Checkpoint eventos_v1 sem last_sequence valido; GC bloqueado".to_owned())?;
        let hash_esperado = checkpoint
            .get_str("rolling_hash")
            .map_err(|_| "Checkpoint eventos_v1 sem rolling_hash valido; GC bloqueado".to_owned())?;
        if hash_esperado.len() != 64 || !hash_esperado.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err("Checkpoint eventos_v1 possui rolling_hash invalido; GC bloqueado".to_owned());
        }
        let (quantidade, ultimo, rolling_hash) = self.calcular_checkpoint_eventos().await?;
        if esperado != quantidade || ultima_esperada != ultimo || hash_esperado != rolling_hash {
            return Err("Integridade do historico Omega divergente: contagem, sequencia ou rolling_hash nao confere; GC bloqueado".to_owned());
        }
        Ok(())
    }

    async fn reordenar_eventos_por_tempo(&self) -> Result<(), String> {
        use futures_util::TryStreamExt;

        self.referencias_meta
            .update_one(doc! { "_id": "eventos_v1" }, doc! { "$set": { "reordering": true } })
            .await
            .map_err(|_| "Falha ao marcar reordenacao historica Omega".to_owned())?;
        let mut cursor = self
            .eventos
            .find(doc! {})
            .sort(doc! { "updated_at_unix": 1, "_id": 1 })
            .await
            .map_err(|_| "Falha ao ordenar historico Omega pela linha do tempo".to_owned())?;
        let mut documentos = Vec::new();
        while let Some(documento) = cursor
            .try_next()
            .await
            .map_err(|_| "Falha ao percorrer historico Omega para reordenacao".to_owned())?
        {
            documentos.push(documento);
        }
        for (indice, documento) in documentos.iter().enumerate() {
            let id = documento
                .get("_id")
                .cloned()
                .ok_or_else(|| "Evento Omega sem identificador durante reordenacao".to_owned())?;
            let sequence = -i64::try_from(indice + 1).map_err(|_| "Historico Omega excedeu limite de sequencias".to_owned())?;
            self.eventos
                .update_one(doc! { "_id": id }, doc! { "$set": { "sequence": sequence } })
                .await
                .map_err(|_| "Falha ao reservar sequencia temporaria Omega".to_owned())?;
        }
        for (indice, documento) in documentos.iter().enumerate() {
            let id = documento
                .get("_id")
                .cloned()
                .ok_or_else(|| "Evento Omega sem identificador durante reordenacao".to_owned())?;
            let sequence = i64::try_from(indice + 1).map_err(|_| "Historico Omega excedeu limite de sequencias".to_owned())?;
            self.eventos
                .update_one(doc! { "_id": id }, doc! { "$set": { "sequence": sequence } })
                .await
                .map_err(|_| "Falha ao aplicar sequencia historica Omega".to_owned())?;
        }
        let quantidade = i64::try_from(documentos.len()).map_err(|_| "Historico Omega excedeu limite de sequencias".to_owned())?;
        self.sequencias
            .update_one(doc! { "_id": "omega_global" }, doc! { "$set": { "value": quantidade } })
            .upsert(true)
            .await
            .map_err(|_| "Falha ao sincronizar sequencia global Omega".to_owned())?;
        self.atualizar_checkpoint_eventos(quantidade).await
    }

    async fn registrar_evento_documento(&self, mut evento: Document) -> Result<i64, String> {
        let id = evento
            .get("_id")
            .cloned()
            .ok_or_else(|| "Evento Omega sem identificador deterministico".to_owned())?;
        if let Some(existente) = self
            .eventos
            .find_one(doc! { "_id": id.clone() })
            .await
            .map_err(|_| "Falha ao consultar idempotencia do evento Omega".to_owned())?
        {
            if let Ok(sequence) = existente.get_i64("sequence") {
                return Ok(sequence);
            }
            let sequence = self.proxima_sequencia().await?;
            self.eventos
                .update_one(doc! { "_id": id }, doc! { "$set": { "sequence": sequence } })
                .await
                .map_err(|_| "Falha ao completar sequencia de evento Omega".to_owned())?;
            self.atualizar_checkpoint_eventos(sequence).await?;
            return Ok(sequence);
        }
        let sequence = self.proxima_sequencia().await?;
        evento.insert("sequence", sequence);
        match self.eventos.insert_one(evento).await {
            Ok(_) => {
                self.atualizar_checkpoint_eventos(sequence).await?;
                Ok(sequence)
            }
            Err(erro) if erro.to_string().contains("E11000") => {
                let existente = self
                    .eventos
                    .find_one(doc! { "_id": id })
                    .await
                    .map_err(|_| "Falha ao recuperar evento Omega concorrente".to_owned())?
                    .ok_or_else(|| "Evento Omega concorrente nao foi encontrado".to_owned())?;
                Ok(existente.get_i64("sequence").map_err(|_| "Evento Omega concorrente sem sequencia".to_owned())?)
            }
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
    ) -> Result<i64, String> {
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

    async fn atualizar_contagem_geracao(&self, generation_id: &str) -> Result<(), String> {
        let count = self
            .referencias
            .count_documents(doc! { "generation_id": generation_id })
            .await
            .map_err(|erro| format!("Falha ao validar contagem da geracao Omega: {erro}"))?;
        let count = i64::try_from(count).map_err(|_| "Quantidade de referencias da geracao excedeu o limite".to_owned())?;
        let atualizado = self
            .referencias_meta
            .update_one(
                doc! { "_id": "eventos_v1", "active_generation": generation_id },
                doc! { "$set": { "active_generation_count": count } },
            )
            .await
            .map_err(|erro| format!("Falha ao atualizar contagem da geracao Omega: {erro}"))?;
        if atualizado.matched_count != 1 {
            return Err("Geracao ativa mudou durante a atualizacao de referencias; GC bloqueado".to_owned());
        }
        Ok(())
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
        let sequence = self
            .registrar_evento_manifesto(account_id, idempotency_key, manifest_hash, manifest, created_at_unix)
            .await?;
        let timestamp = i64::try_from(created_at_unix).map_err(|_| "entrada:Data do commit excede o limite suportado".to_owned())?;
        let generation_id = self.geracao_ativa().await?;
        let filtro = doc! {
            "account_id": account_id,
            "file_id": file_id,
            "generation_id": &generation_id,
            "sequence": { "$lt": sequence }
        };
        let atualizacao = doc! {
            "$set": {
                "account_id": account_id,
                "file_id": file_id,
                "generation_id": &generation_id,
                "idempotency_key": idempotency_key,
                "manifest_hash": manifest_hash,
                "cas_ids": cas_ids.into_iter().collect::<Vec<_>>(),
                "updated_at_unix": timestamp,
                "sequence": sequence,
                "deleted": false
            }
        };
        match self.referencias.update_one(filtro, atualizacao).upsert(true).await {
            Ok(_) => self.atualizar_contagem_geracao(&generation_id).await,
            Err(error) if error.to_string().contains("E11000") => self.atualizar_contagem_geracao(&generation_id).await,
            Err(_) => Err("Falha ao atualizar referencias logicas Omega".to_owned()),
        }
    }

    pub async fn remover_referencia(&self, account_id: &str, file_id: &str) -> Result<(), String> {
        self.executar_com_lock_distribuido(self.remover_referencia_bloqueada(account_id, file_id)).await
    }

    async fn remover_referencia_bloqueada(&self, account_id: &str, file_id: &str) -> Result<(), String> {
        let _operacao = self.operacoes.lock().await;
        self.validar_checkpoint_eventos().await?;
        let generation_id = self.geracao_ativa().await?;
        if account_id.trim().is_empty() || account_id.len() > 256 || file_id.trim().is_empty() || file_id.len() > 128 {
            return Err("entrada:account_id ou file_id invalido".to_owned());
        }

        for _ in 0..16 {
            let existente = self
                .referencias
                .find_one(doc! { "account_id": account_id, "file_id": file_id, "generation_id": &generation_id })
                .await
                .map_err(|_| "Falha ao consultar referencia logica Omega".to_owned())?;

            let filtro = if let Some(documento) = &existente {
                let sequence = documento
                    .get_i64("sequence")
                    .map_err(|_| "Referencia logica sem sequencia consistente".to_owned())?;
                doc! {
                    "account_id": account_id,
                    "file_id": file_id,
                    "generation_id": &generation_id,
                    "sequence": sequence
                }
            } else {
                doc! { "account_id": account_id, "file_id": file_id, "generation_id": &generation_id }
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
            let sequence = self
                .registrar_evento_documento(doc! {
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
                    "generation_id": &generation_id,
                    "idempotency_key": tombstone_key,
                    "manifest_hash": "",
                    "cas_ids": [],
                    "updated_at_unix": i64::try_from(timestamp)
                        .map_err(|_| "Horario invalido".to_owned())?,
                    "sequence": sequence,
                    "deleted": true
                }
            };

            match self.referencias.update_one(filtro, atualizacao).upsert(true).await {
                Ok(resultado) if resultado.matched_count == 1 || resultado.upserted_id.is_some() => {
                    self.atualizar_contagem_geracao(&generation_id).await?;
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

        let _operacao = self.operacoes.lock().await;
        self.validar_checkpoint_eventos().await?;
        let generation_id = self.geracao_ativa().await?;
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
            "generation_id": &generation_id,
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
        self.executar_com_lock_distribuido(self.confirmar_bloqueado(pedido)).await
    }

    async fn confirmar_bloqueado(&self, pedido: PedidoCommitOmega) -> Result<ResultadoCommitOmega, String> {
        let _operacao = self.operacoes.lock().await;
        self.validar_checkpoint_eventos().await?;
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
    async fn rolling_hash_detecta_adulteracao_e_bloqueia_gc() {
        use mongodb::bson::doc;

        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_hash_{}", uuid::Uuid::new_v4());
        let servico = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let manifest = json!({
            "file_id": "arquivo-hash",
            "chunks": [{
                "cas_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            }]
        });
        let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
        servico
            .confirmar(PedidoCommitOmega {
                account_id: "conta-hash".to_owned(),
                idempotency_key: "commit-hash-00000001".to_owned(),
                manifest_hash,
                manifest,
                created_at_unix: 1_900_000_000,
            })
            .await
            .unwrap();

        servico
            .eventos
            .update_one(
                doc! { "_id": "commit:conta-hash:commit-hash-00000001" },
                doc! { "$set": { "manifest_hash": "f".repeat(64) } },
            )
            .await
            .unwrap();

        assert!(servico.validar_checkpoint_eventos().await.is_err());
        assert!(
            servico
                .verificar_referencias_lote("conta-hash", &["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned()],)
                .await
                .is_err()
        );
        cliente.database(&banco_nome).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "Executado pela CI com MongoDB descartavel"]
    async fn checkpoint_degradado_sem_hash_ou_contagem_bloqueia_gc() {
        use mongodb::bson::doc;

        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_checkpoint_degradado_{}", uuid::Uuid::new_v4());
        let servico = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let cas = "c".repeat(64);
        let manifest = json!({
            "file_id": "arquivo-checkpoint-degradado",
            "chunks": [{ "cas_id": cas }]
        });
        let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
        servico
            .confirmar(PedidoCommitOmega {
                account_id: "conta-checkpoint-degradado".to_owned(),
                idempotency_key: "commit-checkpoint-000001".to_owned(),
                manifest_hash,
                manifest,
                created_at_unix: 1_900_000_000,
            })
            .await
            .unwrap();

        let original = servico.referencias_meta.find_one(doc! { "_id": "eventos_v1" }).await.unwrap().unwrap();

        for campo in ["rolling_hash", "event_count", "last_sequence"] {
            servico
                .referencias_meta
                .update_one(doc! { "_id": "eventos_v1" }, doc! { "$unset": { campo: "" } })
                .await
                .unwrap();

            assert!(servico.validar_checkpoint_eventos().await.is_err(), "{campo} ausente deve falhar fechado");
            assert!(
                servico
                    .verificar_referencias_lote("conta-checkpoint-degradado", std::slice::from_ref(&cas))
                    .await
                    .is_err(),
                "GC deve ser bloqueado quando {campo} estiver ausente"
            );

            servico
                .referencias_meta
                .replace_one(doc! { "_id": "eventos_v1" }, original.clone())
                .await
                .unwrap();
        }

        for campo in ["active_generation", "active_generation_count"] {
            servico
                .referencias_meta
                .update_one(doc! { "_id": "eventos_v1" }, doc! { "$unset": { campo: "" } })
                .await
                .unwrap();
            assert!(
                servico
                    .verificar_referencias_lote("conta-checkpoint-degradado", std::slice::from_ref(&cas))
                    .await
                    .is_err(),
                "GC deve ser bloqueado quando {campo} estiver ausente"
            );
            servico
                .referencias_meta
                .replace_one(doc! { "_id": "eventos_v1" }, original.clone())
                .await
                .unwrap();
        }

        servico
            .referencias_meta
            .update_one(doc! { "_id": "eventos_v1" }, doc! { "$set": { "active_generation": "geracao-inexistente" } })
            .await
            .unwrap();
        assert!(
            servico
                .verificar_referencias_lote("conta-checkpoint-degradado", std::slice::from_ref(&cas))
                .await
                .is_err()
        );
        servico.referencias_meta.replace_one(doc! { "_id": "eventos_v1" }, original).await.unwrap();

        cliente.database(&banco_nome).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "Executado pela CI com MongoDB descartavel"]
    async fn consulta_concorrente_preserva_geracao_ativa_ate_promocao() {
        use mongodb::bson::doc;
        use std::sync::Arc;
        use tokio::sync::Barrier;

        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_geracao_{}", uuid::Uuid::new_v4());
        let servico = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let cas_a = "d".repeat(64);
        let cas_b = "e".repeat(64);
        for (arquivo, cas, chave) in [
            ("arquivo-geracao-a", cas_a.clone(), "commit-geracao-000001"),
            ("arquivo-geracao-b", cas_b.clone(), "commit-geracao-000002"),
        ] {
            let manifest = json!({
                "file_id": arquivo,
                "chunks": [{ "cas_id": cas }]
            });
            let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
            servico
                .confirmar(PedidoCommitOmega {
                    account_id: "conta-geracao".to_owned(),
                    idempotency_key: chave.to_owned(),
                    manifest_hash,
                    manifest,
                    created_at_unix: 1_900_000_000,
                })
                .await
                .unwrap();
        }

        let metadata = servico.referencias_meta.find_one(doc! { "_id": "eventos_v1" }).await.unwrap().unwrap();
        let geracao_anterior = metadata.get_str("active_generation").unwrap().to_owned();
        let nova_geracao = uuid::Uuid::new_v4().to_string();
        servico
            .referencias
            .insert_one(doc! {
                "account_id": "conta-geracao",
                "file_id": "arquivo-geracao-a",
                "generation_id": &nova_geracao,
                "idempotency_key": "commit-geracao-000001",
                "manifest_hash": "a".repeat(64),
                "cas_ids": [cas_a.clone()],
                "updated_at_unix": 1_900_000_000_i64,
                "sequence": 1_i64,
                "deleted": false
            })
            .await
            .unwrap();

        let barreira = Arc::new(Barrier::new(2));
        let escritor = {
            let servico = servico.clone();
            let barreira = barreira.clone();
            let nova_geracao = nova_geracao.clone();
            let cas_b = cas_b.clone();
            let geracao_anterior = geracao_anterior.clone();
            tokio::spawn(async move {
                barreira.wait().await;
                tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                servico
                    .referencias
                    .insert_one(doc! {
                        "account_id": "conta-geracao",
                        "file_id": "arquivo-geracao-b",
                        "generation_id": &nova_geracao,
                        "idempotency_key": "commit-geracao-000002",
                        "manifest_hash": "b".repeat(64),
                        "cas_ids": [cas_b],
                        "updated_at_unix": 1_900_000_001_i64,
                        "sequence": 2_i64,
                        "deleted": false
                    })
                    .await
                    .unwrap();
                servico
                    .referencias_meta
                    .update_one(
                        doc! { "_id": "eventos_v1", "active_generation": &geracao_anterior },
                        doc! { "$set": { "active_generation": &nova_geracao, "active_generation_count": 2_i64 } },
                    )
                    .await
                    .unwrap();
            })
        };

        barreira.wait().await;
        for _ in 0..8 {
            let referencias = servico
                .verificar_referencias_lote("conta-geracao", &[cas_a.clone(), cas_b.clone()])
                .await
                .unwrap();
            assert_eq!(referencias.len(), 2);
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        escritor.await.unwrap();

        let referencias = servico
            .verificar_referencias_lote("conta-geracao", &[cas_a.clone(), cas_b.clone()])
            .await
            .unwrap();
        assert_eq!(referencias.len(), 2);
        assert_ne!(geracao_anterior, nova_geracao);
        cliente.database(&banco_nome).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "Executado pela CI com MongoDB descartavel"]
    async fn lock_distribuido_serializa_instancias_alpha_core() {
        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_lock_{}", uuid::Uuid::new_v4());
        let primeira = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let segunda = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();

        let owner = primeira.adquirir_bloqueio_distribuido().await.unwrap();
        assert!(segunda.adquirir_bloqueio_distribuido().await.is_err());
        primeira.liberar_bloqueio_distribuido(&owner).await.unwrap();
        let owner_segundo = segunda.adquirir_bloqueio_distribuido().await.unwrap();
        segunda.liberar_bloqueio_distribuido(&owner_segundo).await.unwrap();

        cliente.database(&banco_nome).drop().await.unwrap();
    }

    #[tokio::test]
    #[ignore = "Executado pela CI com MongoDB descartavel"]
    async fn reconciliacao_reinsere_commit_antigo_antes_de_tombstone_recente() {
        use mongodb::bson::doc;
        use std::time::{SystemTime, UNIX_EPOCH};

        let uri = std::env::var("MONGODB_URI_TESTE").unwrap();
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_omega_order_{}", uuid::Uuid::new_v4());
        let servico = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let cas = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let manifest = json!({
            "file_id": "arquivo-ordem",
            "chunks": [{ "cas_id": cas }]
        });
        let manifest_hash = blake3::hash(&serializar_manifesto_canonico(&manifest).unwrap()).to_hex().to_string();
        servico
            .commits
            .insert_one(doc! {
                "account_id": "conta-ordem",
                "idempotency_key": "commit-antigo-00000001",
                "manifest_hash": &manifest_hash,
                "manifest": mongodb::bson::to_bson(&manifest).unwrap(),
                "created_at_unix": i64::try_from(agora.saturating_sub(120)).unwrap()
            })
            .await
            .unwrap();
        servico.remover_referencia("conta-ordem", "arquivo-ordem").await.unwrap();

        let recuperado = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let referencia = recuperado
            .referencias
            .find_one(doc! {
                "account_id": "conta-ordem",
                "file_id": "arquivo-ordem"
            })
            .await
            .unwrap()
            .unwrap();
        assert!(referencia.get_bool("deleted").unwrap());
        assert!(
            recuperado
                .verificar_referencias_lote("conta-ordem", &[cas.to_owned()])
                .await
                .unwrap()
                .is_empty()
        );
        cliente.database(&banco_nome).drop().await.unwrap();
    }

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
        let ultimo_evento_concorrente = servico
            .eventos
            .find_one(mongodb::bson::doc! {
                "account_id": "conta-integracao",
                "file_id": "arquivo-concorrente"
            })
            .sort(mongodb::bson::doc! { "sequence": -1 })
            .await
            .unwrap()
            .unwrap();
        let ultima_operacao_removeu = ultimo_evento_concorrente.get_bool("deleted").unwrap();
        let apos_concorrencia = servico
            .verificar_referencias_lote(
                "conta-integracao",
                &["dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd".to_owned()],
            )
            .await
            .unwrap();
        assert_eq!(apos_concorrencia.is_empty(), ultima_operacao_removeu);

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

        let manifesto_mais_antigo = json!({
            "file_id": "arquivo-sequencia",
            "chunks": [{ "cas_id": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" }]
        });
        let manifesto_mais_novo = json!({
            "file_id": "arquivo-sequencia",
            "chunks": [{ "cas_id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb" }]
        });
        let instante_igual = 1_800_000_100_u64;
        let chave_lexica_maior = "zzzzzzzzzzzzzzzz-seq";
        let chave_lexica_menor = "aaaaaaaaaaaaaaaa-seq";
        let pedido_mais_antigo = PedidoCommitOmega {
            account_id: "conta-sequencia".to_owned(),
            idempotency_key: chave_lexica_maior.to_owned(),
            manifest_hash: blake3::hash(&serializar_manifesto_canonico(&manifesto_mais_antigo).unwrap())
                .to_hex()
                .to_string(),
            manifest: manifesto_mais_antigo,
            created_at_unix: instante_igual,
        };
        let pedido_mais_novo = PedidoCommitOmega {
            account_id: "conta-sequencia".to_owned(),
            idempotency_key: chave_lexica_menor.to_owned(),
            manifest_hash: blake3::hash(&serializar_manifesto_canonico(&manifesto_mais_novo).unwrap()).to_hex().to_string(),
            manifest: manifesto_mais_novo,
            created_at_unix: instante_igual,
        };
        servico_reaberto.confirmar(pedido_mais_antigo).await.unwrap();
        servico_reaberto.confirmar(pedido_mais_novo).await.unwrap();
        let evento_antigo = servico_reaberto
            .eventos
            .find_one(mongodb::bson::doc! {
                "_id": format!("commit:conta-sequencia:{chave_lexica_maior}")
            })
            .await
            .unwrap()
            .unwrap();
        let evento_novo = servico_reaberto
            .eventos
            .find_one(mongodb::bson::doc! {
                "_id": format!("commit:conta-sequencia:{chave_lexica_menor}")
            })
            .await
            .unwrap()
            .unwrap();
        assert!(evento_novo.get_i64("sequence").unwrap() > evento_antigo.get_i64("sequence").unwrap());
        let referencias_sequenciais = servico_reaberto
            .verificar_referencias_lote(
                "conta-sequencia",
                &[
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            referencias_sequenciais,
            vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()]
        );

        let manifesto_commit_sem_evento = json!({
            "file_id": "arquivo-crash-commit",
            "chunks": [{ "cas_id": "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc" }]
        });
        let hash_commit_sem_evento = blake3::hash(&serializar_manifesto_canonico(&manifesto_commit_sem_evento).unwrap())
            .to_hex()
            .to_string();
        servico_reaberto
            .commits
            .insert_one(mongodb::bson::doc! {
                "account_id": "conta-crash",
                "idempotency_key": "commit-crash-sem-evento-0001",
                "manifest_hash": &hash_commit_sem_evento,
                "manifest": mongodb::bson::to_document(&manifesto_commit_sem_evento).unwrap(),
                "created_at_unix": instante_igual as i64
            })
            .await
            .unwrap();
        let servico_recuperado = ServicoArmazenamento::conectar(&cliente, &banco_nome).await.unwrap();
        let referencias_recuperadas = servico_recuperado
            .verificar_referencias_lote("conta-crash", &["cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_owned()])
            .await
            .unwrap();
        assert_eq!(
            referencias_recuperadas,
            vec!["cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc".to_owned()]
        );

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

        let evento_de_exclusao = servico_recuperado
            .eventos
            .find_one(mongodb::bson::doc! { "deleted": true })
            .await
            .unwrap()
            .unwrap();
        let id_evento_exclusao = evento_de_exclusao.get("_id").cloned().unwrap();
        servico_recuperado
            .eventos
            .delete_one(mongodb::bson::doc! { "_id": id_evento_exclusao })
            .await
            .unwrap();
        assert!(ServicoArmazenamento::conectar(&cliente, &banco_nome).await.is_err());

        let banco_migracao = format!("alpha_core_omega_migracao_{}", uuid::Uuid::new_v4());
        let banco_legado = cliente.database(&banco_migracao);
        banco_legado
            .collection::<mongodb::bson::Document>("omega_referencias")
            .insert_one(mongodb::bson::doc! {
                "account_id": "conta-migracao",
                "file_id": "arquivo-migracao",
                "idempotency_key": "snapshot-antigo-0001",
                "manifest_hash": "hash-antigo",
                "cas_ids": ["aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"],
                "updated_at_unix": 100_i64,
                "deleted": false
            })
            .await
            .unwrap();
        banco_legado
            .collection::<mongodb::bson::Document>("commits_omega")
            .insert_one(mongodb::bson::doc! {
                "account_id": "conta-migracao",
                "idempotency_key": "commit-migracao-novo-0001",
                "manifest_hash": "hash-novo",
                "manifest": {
                    "file_id": "arquivo-migracao",
                    "chunks": [{
                        "cas_id": "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"
                    }]
                },
                "created_at_unix": 200_i64
            })
            .await
            .unwrap();
        let servico_migrado = ServicoArmazenamento::conectar(&cliente, &banco_migracao).await.unwrap();
        let referencias_migradas = servico_migrado
            .verificar_referencias_lote(
                "conta-migracao",
                &[
                    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa".to_owned(),
                    "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned(),
                ],
            )
            .await
            .unwrap();
        assert_eq!(
            referencias_migradas,
            vec!["bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb".to_owned()]
        );
        cliente.database(&banco_migracao).drop().await.unwrap();

        cliente.database(&banco_nome).drop().await.unwrap();
    }
}
