use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, VerifyingKey};
use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use mongodb::options::IndexOptions;
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::configuracao::Configuracao;

#[derive(Clone)]
pub struct ServicoIdentidades {
    cliente: Client,
    chaves: Collection<DocumentoChave>,
    revogacoes: Collection<DocumentoRevogacao>,
    nonces: Collection<DocumentoNonce>,
    sessoes: Collection<DocumentoSessao>,
    auditoria: Collection<DocumentoAuditoriaIdentidade>,
    recuperacoes: Collection<DocumentoRecuperacao>,
    fundadores: Collection<DocumentoFundador>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoChave {
    #[serde(rename = "_id")]
    id: String,
    aplicativo: String,
    identificador: String,
    #[serde(default)]
    sujeito: Option<String>,
    chave_publica: String,
    #[serde(default)]
    semente_privada_cifrada: Option<String>,
    #[serde(default)]
    semente_privada_salt: Option<String>,
    #[serde(default)]
    semente_privada_nonce: Option<String>,
    #[serde(default)]
    semente_privada_iteracoes: Option<u32>,
    #[serde(default)]
    semente_privada_algoritmo: Option<String>,
    estado: String,
    criada_em: DateTime,
    revogada_em: Option<DateTime>,
    motivo_revogacao: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoNonce {
    #[serde(rename = "_id")]
    id: String,
    expira_em_data: DateTime,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoFundador {
    #[serde(rename = "_id")]
    sujeito: String,
    aplicativo: String,
    permissoes: Vec<String>,
    estado: String,
    criado_em: DateTime,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoRecuperacao {
    #[serde(rename = "_id")]
    hash_credencial: String,
    estado: String,
    criada_em: DateTime,
    expira_em_data: DateTime,
    usada_em: Option<DateTime>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoAuditoriaIdentidade {
    #[serde(rename = "_id")]
    id: String,
    acao: String,
    ator: String,
    alvo: String,
    criada_em: DateTime,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoSessao {
    #[serde(rename = "_id")]
    hash_jwt: String,
    jti: Option<String>,
    sujeito: String,
    aplicativo: String,
    identificador_chave: String,
    estado: String,
    criada_em: DateTime,
    expira_em_data: DateTime,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoRevogacao {
    #[serde(rename = "_id")]
    jti: String,
    expira_em: i64,
    expira_em_data: DateTime,
    revogada_em: DateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct ChavePublicaRegistrada {
    pub aplicativo: String,
    pub identificador: String,
    pub sujeito: Option<String>,
    pub chave_publica: String,
    pub estado: String,
    pub criada_em: i64,
    pub revogada_em: Option<i64>,
    pub motivo_revogacao: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct NovaChavePublica {
    pub aplicativo: String,
    pub identificador: String,
    #[serde(default)]
    pub sujeito: Option<String>,
    pub chave_publica: String,
    #[serde(default)]
    pub envelope_semente_privada: Option<EnvelopeSementePrivada>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EnvelopeSementePrivada {
    pub algoritmo: String,
    pub salt_base64: String,
    pub nonce_base64: String,
    pub cifrado_base64: String,
    pub iteracoes: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct PerfilFundador {
    pub url_api_publica: String,
    pub aplicativo: String,
    pub versao_aplicativo: String,
    pub identificador_chave: String,
    pub sujeito_fundador: String,
    pub chave_publica: String,
    pub semente_privada_cifrada: Option<EnvelopeSementePrivada>,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RevogacaoChave {
    pub aplicativo: String,
    pub identificador: String,
    pub motivo: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RevogacaoToken {
    pub identificador_token: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct ResumoIdentidadesGovernanca {
    pub fundadores_ativos: u64,
    pub chaves_ativas: u64,
    pub sessoes_ativas: u64,
    pub recuperacoes_disponiveis: u64,
    pub tokens_revogados: u64,
    pub nonces_ativos: u64,
    pub registros_auditoria: u64,
}

impl ServicoIdentidades {
    pub async fn conectar(cliente: &Client, configuracao: &Configuracao) -> Result<Self, String> {
        let banco = cliente.database(&configuracao.mongodb_banco);
        let chaves = banco.collection::<DocumentoChave>("identidades_chaves");
        let revogacoes = banco.collection::<DocumentoRevogacao>("identidades_tokens_revogados");
        let nonces = banco.collection::<DocumentoNonce>("identidades_nonces");
        let sessoes = banco.collection::<DocumentoSessao>("identidades_sessoes");
        let auditoria = banco.collection::<DocumentoAuditoriaIdentidade>("identidades_auditoria");
        let recuperacoes = banco.collection::<DocumentoRecuperacao>("identidades_recuperacoes");
        let fundadores = banco.collection::<DocumentoFundador>("identidades_fundadores");

        let indice_chaves = IndexModel::builder()
            .keys(doc! { "aplicativo": 1, "identificador": 1 })
            .options(IndexOptions::builder().name("identidade_chave_unica".to_owned()).unique(true).build())
            .build();
        chaves
            .create_index(indice_chaves)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de chaves de identidade: {erro}"))?;

        let indice_nonces = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .name("identidade_nonce_ttl".to_owned())
                    .expire_after(std::time::Duration::ZERO)
                    .build(),
            )
            .build();
        nonces
            .create_index(indice_nonces)
            .await
            .map_err(|erro| format!("Falha ao preparar expiracao de nonces: {erro}"))?;

        let indice_revogacoes = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .name("identidade_token_ttl".to_owned())
                    .expire_after(std::time::Duration::ZERO)
                    .build(),
            )
            .build();
        revogacoes
            .create_index(indice_revogacoes)
            .await
            .map_err(|erro| format!("Falha ao preparar expiracao de tokens revogados: {erro}"))?;

        let indice_sessoes_ttl = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .name("identidade_sessao_ttl".to_owned())
                    .expire_after(std::time::Duration::ZERO)
                    .build(),
            )
            .build();
        sessoes
            .create_index(indice_sessoes_ttl)
            .await
            .map_err(|erro| format!("Falha ao preparar expiracao de sessoes: {erro}"))?;

        let indice_recuperacoes_ttl = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .name("identidade_recuperacao_ttl".to_owned())
                    .expire_after(std::time::Duration::ZERO)
                    .build(),
            )
            .build();
        recuperacoes
            .create_index(indice_recuperacoes_ttl)
            .await
            .map_err(|erro| format!("Falha ao preparar expiracao de credenciais de recuperacao: {erro}"))?;

        let servico = Self {
            cliente: cliente.clone(),
            chaves,
            revogacoes,
            nonces,
            sessoes,
            auditoria,
            recuperacoes,
            fundadores,
        };
        servico.carregar_fundadores_iniciais(configuracao).await?;
        servico.carregar_chaves_iniciais(configuracao).await?;
        Ok(servico)
    }

    async fn carregar_fundadores_iniciais(&self, configuracao: &Configuracao) -> Result<(), String> {
        for sujeito in &configuracao.sujeitos_fundadores {
            let existente = self
                .fundadores
                .find_one(doc! { "_id": sujeito })
                .await
                .map_err(|_| "Falha ao consultar registro de fundador".to_owned())?;
            if existente.is_none() {
                let documento = DocumentoFundador {
                    sujeito: sujeito.clone(),
                    aplicativo: configuracao.aplicativo_administrativo.clone(),
                    permissoes: vec!["telemetria:ler".to_owned(), "governanca:ler".to_owned(), "identidade:gerenciar".to_owned()],
                    estado: "ativo".to_owned(),
                    criado_em: DateTime::now(),
                };
                match self.fundadores.insert_one(documento).await {
                    Ok(_) => {}
                    Err(erro) if erro.to_string().contains("E11000") => {}
                    Err(_) => return Err("Falha ao persistir registro inicial de fundador".to_owned()),
                }
            }
        }
        Ok(())
    }

    pub async fn fundador_autorizado(&self, sujeito: &str, aplicativo: &str) -> Result<bool, String> {
        let registro = self
            .fundadores
            .find_one(doc! {
                "_id": sujeito,
                "aplicativo": aplicativo,
                "estado": "ativo"
            })
            .await
            .map_err(|_| "Falha ao consultar registro de fundador".to_owned())?;
        Ok(registro.is_some())
    }

    pub async fn permissoes_fundador(&self, sujeito: &str, aplicativo: &str) -> Result<Vec<String>, String> {
        let registro = self
            .fundadores
            .find_one(doc! { "_id": sujeito, "aplicativo": aplicativo, "estado": "ativo" })
            .await
            .map_err(|_| "Falha ao consultar permissoes do fundador".to_owned())?
            .ok_or_else(|| "entrada:O fundador nao esta ativo no MongoDB".to_owned())?;
        Ok(registro.permissoes)
    }

    pub async fn listar_fundadores_ativos(&self, aplicativo: &str) -> Result<Vec<String>, String> {
        let mut cursor = self
            .fundadores
            .find(doc! { "aplicativo": aplicativo, "estado": "ativo" })
            .await
            .map_err(|_| "Falha ao listar fundadores".to_owned())?;
        let mut sujeitos = Vec::new();
        while let Some(registro) = cursor.try_next().await.map_err(|_| "Falha ao ler fundadores".to_owned())? {
            sujeitos.push(registro.sujeito);
        }
        sujeitos.sort();
        Ok(sujeitos)
    }

    pub async fn resumo_governanca(&self) -> Result<ResumoIdentidadesGovernanca, String> {
        let fundadores_ativos = self
            .fundadores
            .count_documents(doc! { "estado": "ativo" })
            .await
            .map_err(|_| "Falha ao contar fundadores ativos".to_owned())?;
        let chaves_ativas = self
            .chaves
            .count_documents(doc! { "estado": "ativa" })
            .await
            .map_err(|_| "Falha ao contar chaves ativas".to_owned())?;
        let sessoes_ativas = self
            .sessoes
            .count_documents(doc! { "estado": "ativa", "expira_em_data": { "$gt": DateTime::now() } })
            .await
            .map_err(|_| "Falha ao contar sessoes ativas".to_owned())?;
        let recuperacoes_disponiveis = self
            .recuperacoes
            .count_documents(doc! { "estado": "disponivel", "expira_em_data": { "$gt": DateTime::now() } })
            .await
            .map_err(|_| "Falha ao contar credenciais de recuperacao".to_owned())?;
        let tokens_revogados = self
            .revogacoes
            .count_documents(doc! { "expira_em_data": { "$gt": DateTime::now() } })
            .await
            .map_err(|_| "Falha ao contar tokens revogados".to_owned())?;
        let nonces_ativos = self
            .nonces
            .count_documents(doc! { "expira_em_data": { "$gt": DateTime::now() } })
            .await
            .map_err(|_| "Falha ao contar nonces ativos".to_owned())?;
        let registros_auditoria = self
            .auditoria
            .count_documents(doc! {})
            .await
            .map_err(|_| "Falha ao contar registros de auditoria".to_owned())?;

        Ok(ResumoIdentidadesGovernanca {
            fundadores_ativos,
            chaves_ativas,
            sessoes_ativas,
            recuperacoes_disponiveis,
            tokens_revogados,
            nonces_ativos,
            registros_auditoria,
        })
    }

    async fn carregar_chaves_iniciais(&self, configuracao: &Configuracao) -> Result<(), String> {
        for (aplicativo, chaves) in &configuracao.chaves_aplicativos {
            for (identificador, chave) in chaves {
                let publica = STANDARD.encode(chave.to_bytes());
                let existente = self
                    .chaves
                    .find_one(doc! { "aplicativo": aplicativo, "identificador": identificador })
                    .await
                    .map_err(|erro| format!("Falha ao consultar chave inicial: {erro}"))?;
                if let Some(existente) = existente {
                    if aplicativo == &configuracao.aplicativo_administrativo && existente.sujeito.is_none() {
                        let fundadores = self.listar_fundadores_ativos(aplicativo).await?;
                        if fundadores.len() == 1 {
                            let sujeito = fundadores[0].clone();
                            self.chaves
                                .update_one(
                                    doc! { "_id": &existente.id, "sujeito": { "$exists": false } },
                                    doc! { "$set": { "sujeito": &sujeito } },
                                )
                                .await
                                .map_err(|_| "Falha ao vincular chave administrativa ao fundador".to_owned())?;
                            if let Err(erro) = self.registrar_auditoria("chave_vinculada_fundador", &sujeito, &existente.id).await {
                                tracing::error!(erro = %erro, "Falha ao auditar vinculo de chave administrativa");
                            }
                        }
                    }
                    if existente.chave_publica != publica {
                        tracing::warn!(
                            aplicativo = %aplicativo,
                            identificador = %identificador,
                            "Chave configurada diverge do cofre MongoDB; mantendo a chave persistida. Use o fluxo autenticado de recuperacao/rotacao."
                        );
                    }
                    continue;
                }
                let sujeito = if aplicativo == &configuracao.aplicativo_administrativo {
                    let fundadores = self.listar_fundadores_ativos(aplicativo).await?;
                    if fundadores.len() != 1 {
                        return Err("A chave administrativa inicial precisa de exatamente um fundador ativo para vinculacao".to_owned());
                    }
                    Some(fundadores[0].clone())
                } else {
                    None
                };
                let documento = DocumentoChave {
                    id: format!("{aplicativo}:{identificador}"),
                    aplicativo: aplicativo.clone(),
                    identificador: identificador.clone(),
                    sujeito,
                    chave_publica: publica,
                    semente_privada_cifrada: None,
                    semente_privada_salt: None,
                    semente_privada_nonce: None,
                    semente_privada_iteracoes: None,
                    semente_privada_algoritmo: None,
                    estado: "ativa".to_owned(),
                    criada_em: DateTime::now(),
                    revogada_em: None,
                    motivo_revogacao: None,
                };
                match self.chaves.insert_one(documento).await {
                    Ok(_) => {}
                    Err(erro) if erro.to_string().contains("E11000") => {}
                    Err(erro) => return Err(format!("Falha ao registrar chave inicial: {erro}")),
                }
            }
        }
        Ok(())
    }

    pub async fn validar_assinatura(&self, aplicativo: &str, identificador: &str, assinatura_texto: &str, conteudo: &[u8]) -> Result<(), String> {
        let documento = self
            .chaves
            .find_one(doc! { "aplicativo": aplicativo, "identificador": identificador, "estado": "ativa" })
            .await
            .map_err(|_| "Nao foi possivel consultar o cofre de identidade".to_owned())?
            .ok_or_else(|| "Chave ausente ou revogada".to_owned())?;
        let bytes = STANDARD
            .decode(documento.chave_publica)
            .map_err(|_| "Chave publica persistida invalida".to_owned())?;
        let bytes: [u8; 32] = bytes.try_into().map_err(|_| "Chave publica persistida possui tamanho invalido".to_owned())?;
        let chave = VerifyingKey::from_bytes(&bytes).map_err(|_| "Chave publica persistida invalida".to_owned())?;
        let bytes_assinatura = STANDARD.decode(assinatura_texto).map_err(|_| "Assinatura em formato invalido".to_owned())?;
        let assinatura = Signature::from_slice(&bytes_assinatura).map_err(|_| "Assinatura com tamanho invalido".to_owned())?;
        chave.verify_strict(conteudo, &assinatura).map_err(|_| "Assinatura nao confere".to_owned())
    }

    pub async fn sujeito_da_chave(&self, aplicativo: &str, identificador: &str) -> Result<Option<String>, String> {
        let documento = self
            .chaves
            .find_one(doc! { "aplicativo": aplicativo, "identificador": identificador, "estado": "ativa" })
            .await
            .map_err(|_| "Nao foi possivel consultar o proprietario da chave".to_owned())?;
        Ok(documento.and_then(|chave| chave.sujeito))
    }

    pub async fn registrar_chave(&self, configuracao: &Configuracao, nova: NovaChavePublica) -> Result<(), String> {
        validar_identificador(&nova.aplicativo, "aplicativo")?;
        validar_identificador(&nova.identificador, "identificador")?;
        if !configuracao.versoes_aplicativos.contains_key(&nova.aplicativo) {
            return Err("entrada:O aplicativo nao esta cadastrado".to_owned());
        }
        let sujeito = if nova.aplicativo == configuracao.aplicativo_administrativo {
            let sujeito = nova
                .sujeito
                .as_deref()
                .ok_or_else(|| "entrada:Uma chave administrativa precisa estar vinculada a um fundador".to_owned())?;
            if !self.fundador_autorizado(sujeito, &nova.aplicativo).await? {
                return Err("entrada:O fundador informado nao esta ativo".to_owned());
            }
            Some(sujeito.to_owned())
        } else {
            nova.sujeito.clone()
        };
        if let Some(envelope) = nova.envelope_semente_privada.as_ref() {
            validar_envelope_semente_privada(envelope)?;
        }
        let bytes = STANDARD
            .decode(&nova.chave_publica)
            .map_err(|_| "entrada:A chave publica precisa estar em Base64".to_owned())?;
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "entrada:A chave publica Ed25519 precisa ter 32 bytes".to_owned())?;
        VerifyingKey::from_bytes(&bytes).map_err(|_| "entrada:A chave publica Ed25519 e invalida".to_owned())?;
        let documento = DocumentoChave {
            id: format!("{}:{}", nova.aplicativo, nova.identificador),
            aplicativo: nova.aplicativo,
            identificador: nova.identificador,
            sujeito,
            chave_publica: STANDARD.encode(bytes),
            semente_privada_cifrada: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.cifrado_base64.clone()),
            semente_privada_salt: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.salt_base64.clone()),
            semente_privada_nonce: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.nonce_base64.clone()),
            semente_privada_iteracoes: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.iteracoes),
            semente_privada_algoritmo: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.algoritmo.clone()),
            estado: "ativa".to_owned(),
            criada_em: DateTime::now(),
            revogada_em: None,
            motivo_revogacao: None,
        };
        self.chaves.insert_one(documento).await.map_err(|erro| {
            if erro.to_string().contains("E11000") {
                "entrada:O identificador de chave ja existe e nao pode ser reutilizado".to_owned()
            } else {
                "Falha ao persistir nova chave de identidade".to_owned()
            }
        })?;
        Ok(())
    }

    pub async fn revogar_chave(&self, revogacao: RevogacaoChave) -> Result<bool, String> {
        validar_identificador(&revogacao.aplicativo, "aplicativo")?;
        validar_identificador(&revogacao.identificador, "identificador")?;
        if revogacao.motivo.trim().is_empty() || revogacao.motivo.len() > 240 {
            return Err("entrada:O motivo precisa ter entre 1 e 240 caracteres".to_owned());
        }
        let resultado = self
            .chaves
            .update_one(
                doc! { "aplicativo": &revogacao.aplicativo, "identificador": &revogacao.identificador, "estado": "ativa" },
                doc! { "$set": { "estado": "revogada", "revogada_em": DateTime::now(), "motivo_revogacao": revogacao.motivo.trim() } },
            )
            .await
            .map_err(|_| "Falha ao revogar chave de identidade".to_owned())?;
        Ok(resultado.matched_count == 1)
    }

    pub async fn consultar_chaves(&self, aplicativo: &str) -> Result<Vec<ChavePublicaRegistrada>, String> {
        validar_identificador(aplicativo, "aplicativo")?;
        let mut cursor = self
            .chaves
            .find(doc! { "aplicativo": aplicativo })
            .sort(doc! { "criada_em": -1 })
            .await
            .map_err(|_| "Falha ao consultar chaves de identidade".to_owned())?;
        let mut chaves = Vec::new();
        while let Some(chave) = cursor.try_next().await.map_err(|_| "Falha ao ler chaves de identidade".to_owned())? {
            chaves.push(ChavePublicaRegistrada {
                aplicativo: chave.aplicativo,
                identificador: chave.identificador,
                sujeito: chave.sujeito,
                chave_publica: chave.chave_publica,
                estado: chave.estado,
                criada_em: chave.criada_em.timestamp_millis() / 1000,
                revogada_em: chave.revogada_em.map(|data| data.timestamp_millis() / 1000),
                motivo_revogacao: chave.motivo_revogacao,
            });
        }
        Ok(chaves)
    }

    pub async fn registrar_semente_fundador(
        &self,
        aplicativo: &str,
        identificador: &str,
        sujeito: &str,
        envelope: &EnvelopeSementePrivada,
    ) -> Result<bool, String> {
        validar_envelope_semente_privada(envelope)?;
        if !self.fundador_autorizado(sujeito, aplicativo).await? {
            return Err("entrada:O fundador nao esta ativo para cadastrar a semente privada".to_owned());
        }
        let resultado = self
            .chaves
            .update_one(
                doc! {
                    "aplicativo": aplicativo,
                    "identificador": identificador,
                    "sujeito": sujeito,
                    "estado": "ativa"
                },
                doc! {
                    "$set": {
                        "semente_privada_algoritmo": &envelope.algoritmo,
                        "semente_privada_salt": &envelope.salt_base64,
                        "semente_privada_nonce": &envelope.nonce_base64,
                        "semente_privada_cifrada": &envelope.cifrado_base64,
                        "semente_privada_iteracoes": envelope.iteracoes
                    }
                },
            )
            .await
            .map_err(|_| "Falha ao persistir semente privada cifrada no MongoDB".to_owned())?;
        Ok(resultado.matched_count == 1)
    }

    pub async fn consultar_perfil_fundador(&self, url_api: &str, aplicativo: &str, versao: &str) -> Result<Option<PerfilFundador>, String> {
        let chave = self
            .chaves
            .find_one(doc! { "aplicativo": aplicativo, "estado": "ativa", "sujeito": { "$type": "string" } })
            .sort(doc! { "criada_em": -1 })
            .await
            .map_err(|_| "Falha ao consultar perfil de chave do fundador".to_owned())?;
        let Some(chave) = chave else {
            return Ok(None);
        };
        let Some(sujeito) = chave.sujeito.clone() else {
            return Ok(None);
        };
        if !self.fundador_autorizado(&sujeito, aplicativo).await? {
            return Ok(None);
        }
        let envelope = match (
            chave.semente_privada_algoritmo,
            chave.semente_privada_salt,
            chave.semente_privada_nonce,
            chave.semente_privada_cifrada,
            chave.semente_privada_iteracoes,
        ) {
            (Some(algoritmo), Some(salt_base64), Some(nonce_base64), Some(cifrado_base64), Some(iteracoes)) => Some(EnvelopeSementePrivada {
                algoritmo,
                salt_base64,
                nonce_base64,
                cifrado_base64,
                iteracoes,
            }),
            _ => None,
        };
        Ok(Some(PerfilFundador {
            url_api_publica: url_api.to_owned(),
            aplicativo: chave.aplicativo,
            versao_aplicativo: versao.to_owned(),
            identificador_chave: chave.identificador,
            sujeito_fundador: sujeito,
            chave_publica: chave.chave_publica,
            semente_privada_cifrada: envelope,
        }))
    }

    pub async fn registrar_nonce(&self, aplicativo: &str, identificador_chave: &str, nonce: &str, validade: std::time::Duration) -> Result<bool, String> {
        let agora = DateTime::now().timestamp_millis() / 1000;
        let expira_em = agora.saturating_add(validade.as_secs().min(i64::MAX as u64) as i64);
        let id = hex::encode(Sha256::digest(format!("{aplicativo}:{identificador_chave}:{nonce}").as_bytes()));
        let documento = DocumentoNonce {
            id,
            expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
        };
        match self.nonces.insert_one(documento).await {
            Ok(_) => Ok(true),
            Err(erro) if erro.to_string().contains("E11000") => Ok(false),
            Err(_) => Err("Falha ao registrar nonce distribuido".to_owned()),
        }
    }

    pub async fn recuperar_chave_fundador(
        &self,
        configuracao: &Configuracao,
        credencial: &str,
        sujeito: &str,
        token: &str,
        dados_token: &crate::modelos::DadosToken,
        nova: NovaChavePublica,
    ) -> Result<(), String> {
        if nova.aplicativo != configuracao.aplicativo_administrativo {
            return Err("entrada:Recuperacao permitida somente para o aplicativo administrativo".to_owned());
        }
        if !self.fundador_autorizado(sujeito, &nova.aplicativo).await? {
            return Err("entrada:O sujeito nao consta no registro de fundadores ativos".to_owned());
        }
        if dados_token.sujeito != sujeito
            || dados_token.aplicativo != nova.aplicativo
            || dados_token.identificador_chave != nova.identificador
            || dados_token.expira_em <= DateTime::now().timestamp_millis() as u64 / 1000
        {
            return Err("entrada:Os dados da sessao de recuperacao nao correspondem a nova identidade".to_owned());
        }
        validar_identificador(&nova.aplicativo, "aplicativo")?;
        validar_identificador(&nova.identificador, "identificador")?;
        let envelope = nova
            .envelope_semente_privada
            .as_ref()
            .ok_or_else(|| "entrada:A semente privada cifrada precisa ser cadastrada junto com a chave publica".to_owned())?;
        validar_envelope_semente_privada(envelope)?;
        let bytes = STANDARD
            .decode(&nova.chave_publica)
            .map_err(|_| "entrada:A chave publica precisa estar em Base64".to_owned())?;
        let bytes: [u8; 32] = bytes
            .try_into()
            .map_err(|_| "entrada:A chave publica Ed25519 precisa ter 32 bytes".to_owned())?;
        VerifyingKey::from_bytes(&bytes).map_err(|_| "entrada:A chave publica Ed25519 e invalida".to_owned())?;

        let hash_credencial = hex::encode(Sha256::digest(credencial.as_bytes()));
        let agora = DateTime::now();
        let expira_em = i64::try_from(dados_token.expira_em).unwrap_or(i64::MAX);
        let hash_jwt = hex::encode(Sha256::digest(token.as_bytes()));
        let alvo = format!("{}:{}", nova.aplicativo, nova.identificador);

        let mut sessao = self
            .cliente
            .start_session()
            .await
            .map_err(|erro| format!("Falha ao iniciar transacao de recuperacao: {erro}"))?;
        sessao
            .start_transaction()
            .await
            .map_err(|erro| format!("Falha ao iniciar transacao de recuperacao: {erro}"))?;

        let operacao = async {
            let fundador = self
                .fundadores
                .find_one(doc! { "_id": sujeito, "aplicativo": &nova.aplicativo, "estado": "ativo" })
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao revalidar fundador na transacao: {erro}"))?
                .ok_or_else(|| "entrada:O fundador deixou de estar ativo durante a recuperacao".to_owned())?;
            if dados_token.permissoes.iter().any(|permissao| !fundador.permissoes.contains(permissao)) {
                return Err("entrada:O token contem permissoes que nao estao mais autorizadas para o fundador".to_owned());
            }

            let consumo = self
                .recuperacoes
                .update_one(
                    doc! { "_id": &hash_credencial, "estado": "disponivel", "expira_em_data": { "$gt": agora } },
                    doc! { "$set": { "estado": "usada", "usada_em": agora } },
                )
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao consumir credencial de recuperacao: {erro}"))?;
            if consumo.modified_count != 1 {
                return Err("entrada:Credencial de recuperacao invalida, expirada ou ja utilizada".to_owned());
            }

            let documento_chave = DocumentoChave {
                id: alvo.clone(),
                aplicativo: nova.aplicativo.clone(),
                identificador: nova.identificador.clone(),
                sujeito: Some(sujeito.to_owned()),
                chave_publica: STANDARD.encode(bytes),
                semente_privada_cifrada: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.cifrado_base64.clone()),
                semente_privada_salt: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.salt_base64.clone()),
                semente_privada_nonce: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.nonce_base64.clone()),
                semente_privada_iteracoes: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.iteracoes),
                semente_privada_algoritmo: nova.envelope_semente_privada.as_ref().map(|envelope| envelope.algoritmo.clone()),
                estado: "ativa".to_owned(),
                criada_em: agora,
                revogada_em: None,
                motivo_revogacao: None,
            };
            self.chaves
                .insert_one(documento_chave)
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao registrar nova chave de recuperacao: {erro}"))?;

            self.chaves
                .update_many(
                    doc! { "aplicativo": &nova.aplicativo, "identificador": { "$ne": &nova.identificador }, "estado": "ativa" },
                    doc! { "$set": { "estado": "revogada", "revogada_em": agora, "motivo_revogacao": "recuperacao_de_fundador" } },
                )
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao revogar chaves anteriores: {erro}"))?;

            self.sessoes
                .update_many(
                    doc! { "aplicativo": &nova.aplicativo, "estado": "ativa" },
                    doc! { "$set": { "estado": "revogada" } },
                )
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao revogar sessoes anteriores: {erro}"))?;

            let documento_sessao = DocumentoSessao {
                hash_jwt,
                jti: dados_token.identificador_token.clone(),
                sujeito: dados_token.sujeito.clone(),
                aplicativo: dados_token.aplicativo.clone(),
                identificador_chave: dados_token.identificador_chave.clone(),
                estado: "ativa".to_owned(),
                criada_em: agora,
                expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
            };
            self.sessoes
                .insert_one(documento_sessao)
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao registrar sessao recuperada: {erro}"))?;

            let documento_auditoria = DocumentoAuditoriaIdentidade {
                id: uuid::Uuid::new_v4().to_string(),
                acao: "recuperacao_fundador".to_owned(),
                ator: sujeito.to_owned(),
                alvo: alvo.clone(),
                criada_em: agora,
            };
            self.auditoria
                .insert_one(documento_auditoria)
                .session(&mut sessao)
                .await
                .map_err(|erro| format!("Falha ao registrar auditoria da recuperacao: {erro}"))?;
            Ok::<(), String>(())
        }
        .await;

        if let Err(erro) = operacao {
            let _ = sessao.abort_transaction().await;
            return Err(erro);
        }
        sessao
            .commit_transaction()
            .await
            .map_err(|erro| format!("Falha ao confirmar transacao de recuperacao: {erro}"))?;
        Ok(())
    }

    pub async fn registrar_auditoria(&self, acao: &str, ator: &str, alvo: &str) -> Result<(), String> {
        if acao.is_empty() || acao.len() > 80 || ator.is_empty() || ator.len() > 128 || alvo.is_empty() || alvo.len() > 256 {
            return Err("entrada:Dados de auditoria invalidos".to_owned());
        }
        let documento = DocumentoAuditoriaIdentidade {
            id: uuid::Uuid::new_v4().to_string(),
            acao: acao.to_owned(),
            ator: ator.to_owned(),
            alvo: alvo.to_owned(),
            criada_em: DateTime::now(),
        };
        self.auditoria
            .insert_one(documento)
            .await
            .map_err(|_| "Falha ao registrar auditoria de identidade".to_owned())?;
        Ok(())
    }

    pub async fn registrar_sessao(&self, token: &str, dados: &crate::modelos::DadosToken) -> Result<bool, String> {
        let hash_jwt = hex::encode(Sha256::digest(token.as_bytes()));
        let agora = DateTime::now();
        let expira_em = i64::try_from(dados.expira_em).unwrap_or(i64::MAX);
        if expira_em <= agora.timestamp_millis() / 1000 {
            return Ok(false);
        }
        let documento = DocumentoSessao {
            hash_jwt: hash_jwt.clone(),
            jti: dados.identificador_token.clone(),
            sujeito: dados.sujeito.clone(),
            aplicativo: dados.aplicativo.clone(),
            identificador_chave: dados.identificador_chave.clone(),
            estado: "ativa".to_owned(),
            criada_em: agora,
            expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
        };
        match self.sessoes.insert_one(documento).await {
            Ok(_) => Ok(true),
            Err(erro) if erro.to_string().contains("E11000") => {
                let existente = self
                    .sessoes
                    .find_one(doc! { "_id": &hash_jwt })
                    .await
                    .map_err(|_| "Falha ao consultar sessao de identidade".to_owned())?;
                Ok(existente.is_some_and(|sessao| {
                    sessao.estado == "ativa"
                        && sessao.sujeito == dados.sujeito
                        && sessao.aplicativo == dados.aplicativo
                        && sessao.identificador_chave == dados.identificador_chave
                }))
            }
            Err(_) => Err("Falha ao registrar sessao de identidade".to_owned()),
        }
    }

    pub async fn sessao_ativa(&self, token: &str) -> Result<bool, String> {
        let hash_jwt = hex::encode(Sha256::digest(token.as_bytes()));
        let sessao = self
            .sessoes
            .find_one(doc! {
                "_id": hash_jwt,
                "estado": "ativa",
                "expira_em_data": { "$gt": DateTime::now() }
            })
            .await
            .map_err(|_| "Falha ao consultar sessao administrativa no MongoDB".to_owned())?;
        Ok(sessao.is_some())
    }

    pub async fn revogar_token(&self, revogacao: RevogacaoToken) -> Result<(), String> {
        validar_identificador(&revogacao.identificador_token, "identificador_token")?;
        if revogacao.identificador_token.len() < 16 {
            return Err("entrada:O identificador do token precisa ter ao menos 16 caracteres".to_owned());
        }
        let agora = DateTime::now().timestamp_millis() / 1000;
        let expira_em = agora.saturating_add(31_536_000);
        let documento = DocumentoRevogacao {
            jti: revogacao.identificador_token.clone(),
            expira_em,
            expira_em_data: DateTime::from_millis(expira_em.saturating_mul(1000)),
            revogada_em: DateTime::now(),
        };
        match self.revogacoes.insert_one(documento).await {
            Ok(_) => {}
            Err(erro) if erro.to_string().contains("E11000") => {}
            Err(_) => return Err("Falha ao registrar revogacao de token".to_owned()),
        }
        self.sessoes
            .update_many(
                doc! { "jti": &revogacao.identificador_token, "estado": "ativa" },
                doc! { "$set": { "estado": "revogada" } },
            )
            .await
            .map_err(|_| "Falha ao revogar sessoes vinculadas ao token".to_owned())?;
        Ok(())
    }

    pub async fn token_revogado(&self, identificador: &str) -> Result<bool, String> {
        let agora = DateTime::now().timestamp_millis() / 1000;
        self.revogacoes
            .find_one(doc! { "_id": identificador, "expira_em": { "$gt": agora } })
            .await
            .map(|documento| documento.is_some())
            .map_err(|_| "Nao foi possivel consultar revogacao do token".to_owned())
    }
}

pub fn validar_identificador(valor: &str, campo: &str) -> Result<(), String> {
    if valor.is_empty()
        || valor.len() > 128
        || !valor
            .bytes()
            .all(|caractere| caractere.is_ascii_alphanumeric() || matches!(caractere, b'.' | b'_' | b'-'))
    {
        Err(format!("entrada:O campo {campo} possui formato invalido"))
    } else {
        Ok(())
    }
}

pub fn identificador_chave(publica: &[u8]) -> String {
    let resumo = Sha256::digest(publica);
    hex::encode(&resumo[..8])
}

fn validar_envelope_semente_privada(envelope: &EnvelopeSementePrivada) -> Result<(), String> {
    if envelope.algoritmo != "PBKDF2-SHA-256/AES-256-GCM" || envelope.iteracoes != 600_000 {
        return Err("entrada:Algoritmo ou parametros de cifragem da semente privada nao autorizados".to_owned());
    }
    let salt = STANDARD
        .decode(&envelope.salt_base64)
        .map_err(|_| "entrada:Salt da semente privada possui Base64 invalido".to_owned())?;
    let nonce = STANDARD
        .decode(&envelope.nonce_base64)
        .map_err(|_| "entrada:Nonce da semente privada possui Base64 invalido".to_owned())?;
    let cifrado = STANDARD
        .decode(&envelope.cifrado_base64)
        .map_err(|_| "entrada:Semente privada cifrada possui Base64 invalido".to_owned())?;
    if salt.len() != 16 || nonce.len() != 12 || cifrado.len() != 48 {
        return Err("entrada:Envelope cifrado da semente privada possui tamanho invalido".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn valida_identificadores_de_aplicativo_e_chave() {
        assert!(validar_identificador("alpha-admin", "aplicativo").is_ok());
        assert!(validar_identificador("instalacao_01", "identificador").is_ok());
        assert!(validar_identificador("../admin", "identificador").is_err());
        assert!(validar_identificador("", "aplicativo").is_err());
    }

    #[tokio::test]
    #[ignore = "requer MONGODB_URI_TESTE apontando para um banco descartavel"]
    async fn gerencia_rotacao_revogacao_e_replay_de_identidades() {
        use std::collections::{HashMap, HashSet};
        use std::time::Duration;

        use ed25519_dalek::{Signer, SigningKey};
        use uuid::Uuid;

        let uri = std::env::var("MONGODB_URI_TESTE").expect("Configure MONGODB_URI_TESTE");
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let nome_banco = format!("alpha_core_identidades_{}", Uuid::new_v4().simple());
        let chave_antiga = SigningKey::from_bytes(&[31_u8; 32]);
        let chave_nova = SigningKey::from_bytes(&[32_u8; 32]);
        let mut chaves = HashMap::new();
        chaves.insert("instalacao-01".to_owned(), chave_antiga.verifying_key());
        let mut chaves_aplicativos = HashMap::new();
        chaves_aplicativos.insert("acta".to_owned(), chaves);
        let mut versoes_aplicativos = HashMap::new();
        versoes_aplicativos.insert("acta".to_owned(), vec!["1.0.0".to_owned()]);
        let configuracao = Configuracao {
            mongodb_uri: uri.clone(),
            mongodb_banco: nome_banco.clone(),
            url_api_publica: "https://api.alphacore.korczaktech.com.br".to_owned(),
            endereco: "127.0.0.1:8080".parse().unwrap(),
            nivel_log: "info".to_owned(),
            confiar_ip_encaminhado: false,
            segredo_token: b"segredo-de-teste-com-mais-de-32-bytes".to_vec(),
            emissor_token: "korczaktech".to_owned(),
            audiencia_token: "alpha-core".to_owned(),
            versoes_aplicativos,
            chaves_aplicativos,
            origens_permitidas: Vec::new(),
            limite_por_ip: 100,
            limite_por_conta: 50,
            janela_limite_segundos: 60,
            tamanho_maximo_corpo: 65_536,
            tolerancia_assinatura_segundos: 300,
            aceitar_assinatura_legada: true,
            aplicativo_administrativo: "alpha-admin".to_owned(),
            sujeitos_fundadores: HashSet::new(),
            intervalo_telemetria_segundos: 60,
            retencao_telemetria_dias: 90,
            identificador_chave_servidor: "alpha-core-test".to_owned(),
            chave_privada_servidor: None,
        };
        let servico = ServicoIdentidades::conectar(&cliente, &configuracao).await.unwrap();
        let conteudo = b"mensagem assinada";
        let assinatura_antiga = STANDARD.encode(chave_antiga.sign(conteudo).to_bytes());
        assert!(servico.validar_assinatura("acta", "instalacao-01", &assinatura_antiga, conteudo).await.is_ok());

        servico
            .registrar_chave(
                &configuracao,
                NovaChavePublica {
                    aplicativo: "acta".to_owned(),
                    identificador: "instalacao-02".to_owned(),
                    sujeito: None,
                    chave_publica: STANDARD.encode(chave_nova.verifying_key().to_bytes()),
                    envelope_semente_privada: None,
                },
            )
            .await
            .unwrap();
        let assinatura_nova = STANDARD.encode(chave_nova.sign(conteudo).to_bytes());
        assert!(servico.validar_assinatura("acta", "instalacao-02", &assinatura_nova, conteudo).await.is_ok());

        assert!(
            servico
                .revogar_chave(RevogacaoChave {
                    aplicativo: "acta".to_owned(),
                    identificador: "instalacao-01".to_owned(),
                    motivo: "rotacao concluida".to_owned(),
                })
                .await
                .unwrap()
        );
        assert!(servico.validar_assinatura("acta", "instalacao-01", &assinatura_antiga, conteudo).await.is_err());
        assert!(servico.validar_assinatura("acta", "instalacao-02", &assinatura_nova, conteudo).await.is_ok());

        assert!(
            servico
                .registrar_nonce("acta", "instalacao-02", "nonce-integracao-0001", Duration::from_secs(600))
                .await
                .unwrap()
        );
        assert!(
            !servico
                .registrar_nonce("acta", "instalacao-02", "nonce-integracao-0001", Duration::from_secs(600))
                .await
                .unwrap()
        );

        servico
            .revogar_token(RevogacaoToken {
                identificador_token: "token-integracao-00000001".to_owned(),
            })
            .await
            .unwrap();
        assert!(servico.token_revogado("token-integracao-00000001").await.unwrap());

        let chaves = servico.consultar_chaves("acta").await.unwrap();
        assert_eq!(chaves.len(), 2);
        assert!(chaves.iter().any(|chave| chave.identificador == "instalacao-01" && chave.estado == "revogada"));
        assert!(chaves.iter().any(|chave| chave.identificador == "instalacao-02" && chave.estado == "ativa"));

        let servico_reiniciado = ServicoIdentidades::conectar(&cliente, &configuracao).await.unwrap();
        assert!(
            servico_reiniciado
                .validar_assinatura("acta", "instalacao-01", &assinatura_antiga, conteudo)
                .await
                .is_err()
        );
        assert!(
            servico_reiniciado
                .validar_assinatura("acta", "instalacao-02", &assinatura_nova, conteudo)
                .await
                .is_ok()
        );

        cliente.database(&nome_banco).drop().await.unwrap();
    }

    #[test]
    fn gera_identificador_estavel_da_chave_publica() {
        let primeiro = identificador_chave(&[7; 32]);
        let segundo = identificador_chave(&[7; 32]);
        assert_eq!(primeiro, segundo);
        assert_eq!(primeiro.len(), 16);
        assert_ne!(primeiro, identificador_chave(&[8; 32]));
    }
}
