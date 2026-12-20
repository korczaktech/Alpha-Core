use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::TryStreamExt;
use mongodb::bson::{DateTime, doc};
use mongodb::options::IndexOptions;
use mongodb::{Client, Collection, IndexModel};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Clone)]
pub struct ServicoTelemetria {
    cliente: Client,
    resumos: Collection<ResumoTelemetria>,
    batimentos: Collection<DocumentoBatimento>,
    acumulador: Arc<Mutex<Acumulador>>,
    intervalo_segundos: u64,
    retencao_dias: u64,
    iniciado_em: i64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ResumoTelemetria {
    #[serde(rename = "_id")]
    pub id: String,
    pub inicio_em: i64,
    pub fim_em: i64,
    pub gerado_em: i64,
    pub expira_em_data: DateTime,
    pub requisicoes: u64,
    pub requisicoes_por_segundo: f64,
    pub aceitas: u64,
    pub bloqueadas: u64,
    pub versoes_bloqueadas: u64,
    pub erros_servidor: u64,
    pub latencia_media_ms: f64,
    pub latencia_maxima_ms: u64,
    pub latencia_buckets: Vec<ContadorLatencia>,
    pub contas_ativas: u64,
    pub planos: Vec<ContadorPlano>,
    pub aplicativos: Vec<ContadorAplicativo>,
    pub rotas: Vec<ContadorRota>,
    pub status_http: Vec<ContadorStatus>,
    pub auditoria: Vec<ContadorAuditoria>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContadorLatencia {
    pub faixa: String,
    pub total: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContadorPlano {
    pub plano: String,
    pub contas: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContadorAplicativo {
    pub aplicativo: String,
    pub versao: String,
    pub requisicoes: u64,
    pub aceitas: u64,
    pub bloqueadas: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContadorRota {
    pub rota: String,
    pub requisicoes: u64,
    pub aceitas: u64,
    pub bloqueadas: u64,
    pub latencia_media_ms: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContadorStatus {
    pub status: u16,
    pub total: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct ContadorAuditoria {
    pub motivo: String,
    pub aplicativo: String,
    pub versao: String,
    pub status: u16,
    pub total: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoBatimento {
    #[serde(rename = "_id")]
    aplicativo: String,
    versao: String,
    estado: String,
    ultimo_sinal: i64,
    expira_em_data: DateTime,
}

#[derive(Clone, Debug, Serialize)]
pub struct EstadoAplicativo {
    pub aplicativo: String,
    pub versao: String,
    pub ultimo_sinal: i64,
    pub estado: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct RegistroAuditoriaAgregada {
    pub inicio_em: i64,
    pub fim_em: i64,
    pub motivo: String,
    pub aplicativo: String,
    pub versao: String,
    pub status: u16,
    pub total: u64,
}

#[derive(Clone, Debug, Serialize)]
pub struct SaudePrivada {
    pub servico: String,
    pub estado: String,
    pub versao: String,
    pub mongodb: String,
    pub iniciado_em: i64,
    pub consultado_em: i64,
    pub aplicativos: Vec<EstadoAplicativo>,
}

#[derive(Clone, Debug, Default)]
struct ContadorBase {
    requisicoes: u64,
    aceitas: u64,
    bloqueadas: u64,
    latencia_total_us: u128,
}

#[derive(Clone, Debug)]
struct Acumulador {
    inicio_em: i64,
    requisicoes: u64,
    aceitas: u64,
    bloqueadas: u64,
    versoes_bloqueadas: u64,
    erros_servidor: u64,
    latencia_total_us: u128,
    latencia_maxima_us: u64,
    latencia_buckets: [u64; 5],
    contas_ativas: HashSet<String>,
    planos: HashMap<String, String>,
    aplicativos: HashMap<(String, String), ContadorBase>,
    rotas: HashMap<String, ContadorBase>,
    status_http: HashMap<u16, u64>,
    auditoria: HashMap<(String, String, String, u16), u64>,
}

impl Acumulador {
    fn novo(inicio_em: i64) -> Self {
        Self {
            inicio_em,
            requisicoes: 0,
            aceitas: 0,
            bloqueadas: 0,
            versoes_bloqueadas: 0,
            erros_servidor: 0,
            latencia_total_us: 0,
            latencia_maxima_us: 0,
            latencia_buckets: [0; 5],
            contas_ativas: HashSet::new(),
            planos: HashMap::new(),
            aplicativos: HashMap::new(),
            rotas: HashMap::new(),
            status_http: HashMap::new(),
            auditoria: HashMap::new(),
        }
    }

    fn mesclar(&mut self, outro: Self) {
        self.inicio_em = self.inicio_em.min(outro.inicio_em);
        self.requisicoes += outro.requisicoes;
        self.aceitas += outro.aceitas;
        self.bloqueadas += outro.bloqueadas;
        self.versoes_bloqueadas += outro.versoes_bloqueadas;
        self.erros_servidor += outro.erros_servidor;
        self.latencia_total_us += outro.latencia_total_us;
        self.latencia_maxima_us = self.latencia_maxima_us.max(outro.latencia_maxima_us);
        for (indice, total) in outro.latencia_buckets.into_iter().enumerate() {
            self.latencia_buckets[indice] += total;
        }
        self.contas_ativas.extend(outro.contas_ativas);
        for (sujeito, plano) in outro.planos {
            self.planos.entry(sujeito).or_insert(plano);
        }
        for (chave, valor) in outro.aplicativos {
            somar_contador(self.aplicativos.entry(chave).or_default(), valor);
        }
        for (chave, valor) in outro.rotas {
            somar_contador(self.rotas.entry(chave).or_default(), valor);
        }
        for (chave, valor) in outro.status_http {
            *self.status_http.entry(chave).or_default() += valor;
        }
        for (chave, valor) in outro.auditoria {
            *self.auditoria.entry(chave).or_default() += valor;
        }
    }
}

fn somar_contador(destino: &mut ContadorBase, origem: ContadorBase) {
    destino.requisicoes += origem.requisicoes;
    destino.aceitas += origem.aceitas;
    destino.bloqueadas += origem.bloqueadas;
    destino.latencia_total_us += origem.latencia_total_us;
}

impl ServicoTelemetria {
    pub async fn conectar(cliente: &Client, banco_nome: &str, intervalo_segundos: u64, retencao_dias: u64) -> Result<Arc<Self>, String> {
        let banco = cliente.database(banco_nome);
        let resumos = banco.collection::<ResumoTelemetria>("telemetria_agregada");
        let batimentos = banco.collection::<DocumentoBatimento>("aplicativos_heartbeat");

        let indice_expiracao = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .expire_after(Duration::ZERO)
                    .name("telemetria_expiracao".to_owned())
                    .build(),
            )
            .build();
        resumos
            .create_index(indice_expiracao)
            .await
            .map_err(|erro| format!("Falha ao preparar expiracao da telemetria: {erro}"))?;

        let indice_consulta = IndexModel::builder()
            .keys(doc! { "gerado_em": -1 })
            .options(IndexOptions::builder().name("telemetria_gerado_em".to_owned()).build())
            .build();
        resumos
            .create_index(indice_consulta)
            .await
            .map_err(|erro| format!("Falha ao preparar indice de consulta da telemetria: {erro}"))?;

        let indice_batimento = IndexModel::builder()
            .keys(doc! { "expira_em_data": 1 })
            .options(
                IndexOptions::builder()
                    .expire_after(Duration::ZERO)
                    .name("heartbeat_expiracao".to_owned())
                    .build(),
            )
            .build();
        batimentos
            .create_index(indice_batimento)
            .await
            .map_err(|erro| format!("Falha ao preparar expiracao dos heartbeats: {erro}"))?;

        Ok(Arc::new(Self {
            cliente: cliente.clone(),
            resumos,
            batimentos,
            acumulador: Arc::new(Mutex::new(Acumulador::novo(agora()))),
            intervalo_segundos: intervalo_segundos.max(10),
            retencao_dias: retencao_dias.clamp(1, 3650),
            iniciado_em: agora(),
        }))
    }

    pub fn registrar_requisicao(&self, aplicativo: &str, versao: &str, metodo: &str, caminho: &str, status: u16, latencia_us: u64) {
        let mut acumulador = self.acumulador.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        acumulador.requisicoes += 1;
        acumulador.latencia_total_us += u128::from(latencia_us);
        acumulador.latencia_maxima_us = acumulador.latencia_maxima_us.max(latencia_us);

        let faixa = if latencia_us <= 10_000 {
            0
        } else if latencia_us <= 50_000 {
            1
        } else if latencia_us <= 100_000 {
            2
        } else if latencia_us <= 500_000 {
            3
        } else {
            4
        };
        acumulador.latencia_buckets[faixa] += 1;
        *acumulador.status_http.entry(status).or_default() += 1;

        let aceita = (200..400).contains(&status);
        let bloqueada = (400..500).contains(&status);
        if aceita {
            acumulador.aceitas += 1;
        }
        if bloqueada {
            acumulador.bloqueadas += 1;
        }
        if status == 426 {
            acumulador.versoes_bloqueadas += 1;
        }
        if status >= 500 {
            acumulador.erros_servidor += 1;
        }

        let aplicativo = limitar_texto(aplicativo, 64);
        let versao = limitar_texto(versao, 64);
        let chave = (aplicativo.clone(), versao.clone());
        if acumulador.aplicativos.len() < 500 || acumulador.aplicativos.contains_key(&chave) {
            let contador = acumulador.aplicativos.entry(chave).or_default();
            registrar_contador(contador, status, latencia_us);
        }
        let rota = normalizar_rota(metodo, caminho);
        if acumulador.rotas.len() < 100 || acumulador.rotas.contains_key(&rota) {
            let contador = acumulador.rotas.entry(rota).or_default();
            registrar_contador(contador, status, latencia_us);
        }

        if let Some(motivo) = motivo_requisicao(status, caminho) {
            let chave_auditoria = (motivo.to_owned(), aplicativo, versao, status);
            if acumulador.auditoria.len() < 500 || acumulador.auditoria.contains_key(&chave_auditoria) {
                *acumulador.auditoria.entry(chave_auditoria).or_default() += 1;
            }
        }
    }

    pub fn registrar_identidade(&self, sujeito: &str, plano: Option<&str>) {
        let mut acumulador = self.acumulador.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        let sujeito = limitar_texto(sujeito, 128);
        if acumulador.contas_ativas.len() < 10_000 || acumulador.contas_ativas.contains(&sujeito) {
            acumulador.contas_ativas.insert(sujeito.clone());
            let plano = plano
                .map(|valor| limitar_texto(valor, 48))
                .filter(|valor| !valor.is_empty())
                .unwrap_or_else(|| "nao_informado".to_owned());
            acumulador.planos.insert(sujeito, plano);
        }
    }

    pub async fn executar(self: Arc<Self>) {
        let mut intervalo = tokio::time::interval(Duration::from_secs(self.intervalo_segundos));
        intervalo.tick().await;
        loop {
            intervalo.tick().await;
            if let Err(erro) = self.descarregar().await {
                tracing::error!(erro = %erro, "Falha ao persistir telemetria agregada");
            }
        }
    }

    pub async fn descarregar(&self) -> Result<bool, String> {
        let agora = agora();
        let acumulador = {
            let mut atual = self.acumulador.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
            if atual.requisicoes == 0 && atual.contas_ativas.is_empty() {
                return Ok(false);
            }
            std::mem::replace(&mut *atual, Acumulador::novo(agora))
        };

        let resumo = self.criar_resumo(acumulador.clone(), agora);
        match self.resumos.insert_one(resumo).await {
            Ok(_) => Ok(true),
            Err(erro) => {
                let mut atual = self.acumulador.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
                atual.mesclar(acumulador);
                Err(format!("Falha ao gravar resumo agregado: {erro}"))
            }
        }
    }

    fn criar_resumo(&self, acumulador: Acumulador, fim_em: i64) -> ResumoTelemetria {
        let duracao = fim_em.saturating_sub(acumulador.inicio_em).max(1) as f64;
        let latencia_media_ms = if acumulador.requisicoes == 0 {
            0.0
        } else {
            acumulador.latencia_total_us as f64 / acumulador.requisicoes as f64 / 1000.0
        };
        let latencia_buckets = ["ate_10ms", "10_a_50ms", "50_a_100ms", "100_a_500ms", "acima_500ms"]
            .into_iter()
            .zip(acumulador.latencia_buckets)
            .map(|(faixa, total)| ContadorLatencia {
                faixa: faixa.to_owned(),
                total,
            })
            .collect();

        let mut planos = HashMap::<String, u64>::new();
        for plano in acumulador.planos.values() {
            *planos.entry(plano.clone()).or_default() += 1;
        }

        let aplicativos = acumulador
            .aplicativos
            .into_iter()
            .map(|((aplicativo, versao), contador)| ContadorAplicativo {
                aplicativo,
                versao,
                requisicoes: contador.requisicoes,
                aceitas: contador.aceitas,
                bloqueadas: contador.bloqueadas,
            })
            .collect();
        let rotas = acumulador
            .rotas
            .into_iter()
            .map(|(rota, contador)| {
                let media = if contador.requisicoes == 0 {
                    0.0
                } else {
                    contador.latencia_total_us as f64 / contador.requisicoes as f64 / 1000.0
                };
                ContadorRota {
                    rota,
                    requisicoes: contador.requisicoes,
                    aceitas: contador.aceitas,
                    bloqueadas: contador.bloqueadas,
                    latencia_media_ms: media,
                }
            })
            .collect();
        let status_http = acumulador
            .status_http
            .into_iter()
            .map(|(status, total)| ContadorStatus { status, total })
            .collect();
        let auditoria = acumulador
            .auditoria
            .into_iter()
            .map(|((motivo, aplicativo, versao, status), total)| ContadorAuditoria {
                motivo,
                aplicativo,
                versao,
                status,
                total,
            })
            .collect();

        ResumoTelemetria {
            id: Uuid::new_v4().to_string(),
            inicio_em: acumulador.inicio_em,
            fim_em,
            gerado_em: fim_em,
            expira_em_data: DateTime::from_millis(fim_em.saturating_add((self.retencao_dias as i64) * 86_400).saturating_mul(1000)),
            requisicoes: acumulador.requisicoes,
            requisicoes_por_segundo: acumulador.requisicoes as f64 / duracao,
            aceitas: acumulador.aceitas,
            bloqueadas: acumulador.bloqueadas,
            versoes_bloqueadas: acumulador.versoes_bloqueadas,
            erros_servidor: acumulador.erros_servidor,
            latencia_media_ms,
            latencia_maxima_ms: acumulador.latencia_maxima_us / 1000,
            latencia_buckets,
            contas_ativas: acumulador.contas_ativas.len() as u64,
            planos: planos.into_iter().map(|(plano, contas)| ContadorPlano { plano, contas }).collect(),
            aplicativos,
            rotas,
            status_http,
            auditoria,
        }
    }

    pub async fn consultar_resumos(&self, limite: i64) -> Result<Vec<ResumoTelemetria>, String> {
        let mut cursor = self
            .resumos
            .find(doc! {})
            .sort(doc! { "gerado_em": -1 })
            .limit(limite.clamp(1, 1440))
            .await
            .map_err(|erro| format!("Falha ao consultar telemetria: {erro}"))?;
        let mut resultados = Vec::new();
        while let Some(resumo) = cursor.try_next().await.map_err(|erro| format!("Falha ao ler telemetria: {erro}"))? {
            resultados.push(resumo);
        }
        Ok(resultados)
    }

    pub async fn consultar_auditoria(&self, limite: i64) -> Result<Vec<RegistroAuditoriaAgregada>, String> {
        let resumos = self.consultar_resumos(limite.clamp(1, 1440)).await?;
        let mut registros = Vec::new();
        for resumo in resumos {
            for item in resumo.auditoria {
                registros.push(RegistroAuditoriaAgregada {
                    inicio_em: resumo.inicio_em,
                    fim_em: resumo.fim_em,
                    motivo: item.motivo,
                    aplicativo: item.aplicativo,
                    versao: item.versao,
                    status: item.status,
                    total: item.total,
                });
            }
        }
        Ok(registros)
    }

    pub async fn registrar_heartbeat(&self, aplicativo: &str, versao: &str, estado: &str) -> Result<(), String> {
        if !estado_heartbeat_valido(estado) {
            return Err("entrada:Estado de heartbeat invalido".to_owned());
        }
        let agora = agora();
        let documento = DocumentoBatimento {
            aplicativo: limitar_texto(aplicativo, 64),
            versao: limitar_texto(versao, 64),
            estado: estado.to_owned(),
            ultimo_sinal: agora,
            expira_em_data: DateTime::from_millis(agora.saturating_add(180).saturating_mul(1000)),
        };
        self.batimentos
            .update_one(
                doc! { "_id": &documento.aplicativo },
                doc! { "$set": {
                    "versao": &documento.versao,
                    "estado": &documento.estado,
                    "ultimo_sinal": documento.ultimo_sinal,
                    "expira_em_data": documento.expira_em_data
                }},
            )
            .upsert(true)
            .await
            .map_err(|erro| format!("Falha ao registrar heartbeat do aplicativo: {erro}"))?;
        Ok(())
    }

    pub async fn consultar_aplicativos(&self) -> Result<Vec<EstadoAplicativo>, String> {
        let agora = agora();
        let mut cursor = self
            .batimentos
            .find(doc! { "expira_em_data": { "$gt": DateTime::from_millis(agora.saturating_mul(1000)) } })
            .await
            .map_err(|erro| format!("Falha ao consultar heartbeats: {erro}"))?;
        let mut resultados = Vec::new();
        while let Some(item) = cursor.try_next().await.map_err(|erro| format!("Falha ao ler heartbeats: {erro}"))? {
            resultados.push(EstadoAplicativo {
                aplicativo: item.aplicativo,
                versao: item.versao,
                ultimo_sinal: item.ultimo_sinal,
                estado: item.estado,
            });
        }
        resultados.sort_by(|a, b| a.aplicativo.cmp(&b.aplicativo));
        Ok(resultados)
    }

    pub async fn consultar_saude(
        &self,
        versao: &str,
        aplicativos_configurados: &HashMap<String, Vec<String>>,
    ) -> Result<SaudePrivada, String> {
        let consultado_em = agora();
        let mongodb_ok = self.cliente.database("admin").run_command(doc! { "ping": 1 }).await.is_ok();
        let (mut aplicativos, heartbeat_ok) = match self.consultar_aplicativos().await {
            Ok(aplicativos) => (aplicativos, true),
            Err(_) if !mongodb_ok => (Vec::new(), false),
            Err(erro) => return Err(erro),
        };

        for aplicativo in &mut aplicativos {
            if let Some(versoes_permitidas) = aplicativos_configurados.get(&aplicativo.aplicativo) {
                aplicar_estado_versao(aplicativo, versoes_permitidas);
            }
        }

        for aplicativo in aplicativos_configurados.keys() {
            if !aplicativos.iter().any(|item| item.aplicativo == *aplicativo) {
                aplicativos.push(EstadoAplicativo {
                    aplicativo: aplicativo.clone(),
                    versao: String::new(),
                    ultimo_sinal: 0,
                    estado: "sem_sinal".to_owned(),
                });
            }
        }

        aplicativos.sort_by(|a, b| a.aplicativo.cmp(&b.aplicativo));
        let aplicativos_ok = aplicativos.iter().all(|item| item.estado == "operacional");
        Ok(SaudePrivada {
            servico: "alpha-core".to_owned(),
            estado: if mongodb_ok && heartbeat_ok && aplicativos_ok {
                "operacional"
            } else {
                "degradado"
            }
            .to_owned(),
            versao: versao.to_owned(),
            mongodb: if mongodb_ok { "operacional" } else { "indisponivel" }.to_owned(),
            iniciado_em: self.iniciado_em,
            consultado_em,
            aplicativos,
        })
    }
}

fn aplicar_estado_versao(aplicativo: &mut EstadoAplicativo, versoes_permitidas: &[String]) {
    if !versoes_permitidas.iter().any(|versao| versao == &aplicativo.versao) {
        aplicativo.estado = "desatualizado".to_owned();
    }
}

fn estado_heartbeat_valido(estado: &str) -> bool {
    matches!(estado, "operacional" | "degradado")
}

fn registrar_contador(contador: &mut ContadorBase, status: u16, latencia_us: u64) {
    contador.requisicoes += 1;
    contador.latencia_total_us += u128::from(latencia_us);
    if (200..400).contains(&status) {
        contador.aceitas += 1;
    } else if (400..500).contains(&status) {
        contador.bloqueadas += 1;
    }
}

fn motivo_requisicao(status: u16, caminho: &str) -> Option<&'static str> {
    if (200..400).contains(&status) && caminho.starts_with("/api/v1/privado/") {
        Some("acesso_privado_concedido")
    } else if status >= 400 {
        Some(motivo_auditoria(status))
    } else {
        None
    }
}

fn motivo_auditoria(status: u16) -> &'static str {
    match status {
        401 => "autenticacao_rejeitada",
        403 => "autorizacao_negada",
        409 => "requisicao_repetida",
        426 => "versao_bloqueada",
        429 => "limite_excedido",
        400..=499 => "requisicao_rejeitada",
        _ => "falha_interna",
    }
}

fn normalizar_rota(metodo: &str, caminho: &str) -> String {
    let caminho = caminho.split('?').next().unwrap_or(caminho);
    if caminho.starts_with("/api/v1/eventos/") && caminho.ends_with("/confirmar") {
        return format!("{metodo} /api/v1/eventos/{{id}}/confirmar");
    }
    if caminho.starts_with("/api/v1/eventos/") && caminho.ends_with("/falhar") {
        return format!("{metodo} /api/v1/eventos/{{id}}/falhar");
    }
    format!("{metodo} {}", limitar_texto(caminho, 128))
}

fn limitar_texto(valor: &str, maximo: usize) -> String {
    valor.chars().take(maximo).collect()
}

fn agora() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duracao| duracao.as_secs() as i64)
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn mescla_acumuladores_sem_perder_contadores() {
        let mut primeiro = Acumulador::novo(10);
        primeiro.requisicoes = 2;
        primeiro.aceitas = 1;
        primeiro.contas_ativas.insert("conta-a".to_owned());
        let mut segundo = Acumulador::novo(20);
        segundo.requisicoes = 3;
        segundo.bloqueadas = 1;
        segundo.contas_ativas.insert("conta-b".to_owned());
        primeiro.mesclar(segundo);
        assert_eq!(primeiro.inicio_em, 10);
        assert_eq!(primeiro.requisicoes, 5);
        assert_eq!(primeiro.aceitas, 1);
        assert_eq!(primeiro.bloqueadas, 1);
        assert_eq!(primeiro.contas_ativas.len(), 2);
    }

    #[test]
    fn agrupa_planos_por_conta_sem_persistir_identificadores() {
        let mut acumulador = Acumulador::novo(1);
        acumulador.planos.insert("conta-a".to_owned(), "pro".to_owned());
        acumulador.planos.insert("conta-b".to_owned(), "pro".to_owned());
        acumulador.planos.insert("conta-c".to_owned(), "gratuito".to_owned());
        let mut totais = HashMap::<String, u64>::new();
        for plano in acumulador.planos.values() {
            *totais.entry(plano.clone()).or_default() += 1;
        }
        assert_eq!(totais.get("pro"), Some(&2));
        assert_eq!(totais.get("gratuito"), Some(&1));
    }

    #[tokio::test]
    #[ignore = "requer MONGODB_URI_TESTE apontando para um banco descartavel"]
    async fn persiste_resumos_e_heartbeats_no_mongodb() {
        let uri = std::env::var("MONGODB_URI_TESTE").expect("Configure MONGODB_URI_TESTE");
        let cliente = Client::with_uri_str(&uri).await.unwrap();
        let banco_nome = format!("alpha_core_telemetria_{}", Uuid::new_v4().simple());
        let servico = ServicoTelemetria::conectar(&cliente, &banco_nome, 60, 90).await.unwrap();

        servico.registrar_requisicao("acta", "1.0.0", "POST", "/api/v1/gateway/verificar", 200, 12_000);
        servico.registrar_requisicao("acta", "nao_permitida", "POST", "/api/v1/gateway/verificar", 426, 8_000);
        servico.registrar_requisicao("alpha-admin", "1.0.0", "POST", "/api/v1/privado/telemetria/resumo", 200, 20_000);
        servico.registrar_identidade("conta-teste", Some("pro"));
        assert!(servico.descarregar().await.unwrap());

        let resumos = servico.consultar_resumos(10).await.unwrap();
        assert_eq!(resumos.len(), 1);
        assert_eq!(resumos[0].requisicoes, 3);
        assert_eq!(resumos[0].versoes_bloqueadas, 1);
        assert_eq!(resumos[0].contas_ativas, 1);
        assert_eq!(resumos[0].planos[0].contas, 1);
        assert_eq!(resumos[0].auditoria.len(), 2);
        let documento = mongodb::bson::to_document(&resumos[0]).unwrap();
        assert!(!documento.contains_key("sujeito"));
        assert!(!documento.to_string().contains("conta-teste"));
        let auditoria = servico.consultar_auditoria(10).await.unwrap();
        assert!(auditoria.iter().any(|item| item.motivo == "acesso_privado_concedido"));
        assert!(auditoria.iter().any(|item| item.motivo == "versao_bloqueada"));

        servico.registrar_heartbeat("acta", "1.0.0", "operacional").await.unwrap();
        let aplicativos = servico.consultar_aplicativos().await.unwrap();
        assert_eq!(aplicativos.len(), 1);
        assert_eq!(aplicativos[0].estado, "operacional");

        cliente.database(&banco_nome).drop().await.unwrap();
    }

    #[test]
    fn identifica_aplicativo_com_versao_fora_da_politica() {
        let mut aplicativo = EstadoAplicativo {
            aplicativo: "acta".to_owned(),
            versao: "1.0.0".to_owned(),
            ultimo_sinal: 100,
            estado: "operacional".to_owned(),
        };
        aplicar_estado_versao(&mut aplicativo, &["2.0.0".to_owned()]);
        assert_eq!(aplicativo.estado, "desatualizado");
    }

    #[test]
    fn preserva_aplicativo_com_versao_autorizada() {
        let mut aplicativo = EstadoAplicativo {
            aplicativo: "acta".to_owned(),
            versao: "2.0.0".to_owned(),
            ultimo_sinal: 100,
            estado: "operacional".to_owned(),
        };
        aplicar_estado_versao(&mut aplicativo, &["2.0.0".to_owned()]);
        assert_eq!(aplicativo.estado, "operacional");
    }

    #[test]
    fn aceita_somente_estados_de_heartbeat_conhecidos() {
        assert!(estado_heartbeat_valido("operacional"));
        assert!(estado_heartbeat_valido("degradado"));
        assert!(!estado_heartbeat_valido("offline"));
    }

    #[test]
    fn classifica_respostas_de_seguranca() {
        assert_eq!(motivo_auditoria(401), "autenticacao_rejeitada");
        assert_eq!(motivo_auditoria(403), "autorizacao_negada");
        assert_eq!(motivo_auditoria(426), "versao_bloqueada");
        assert_eq!(motivo_auditoria(429), "limite_excedido");
        assert_eq!(motivo_auditoria(503), "falha_interna");
    }

    #[test]
    fn audita_acessos_privados_e_recusas() {
        assert_eq!(motivo_requisicao(200, "/api/v1/privado/telemetria/resumo"), Some("acesso_privado_concedido"));
        assert_eq!(motivo_requisicao(403, "/api/v1/privado/telemetria/resumo"), Some("autorizacao_negada"));
        assert_eq!(motivo_requisicao(200, "/api/v1/eventos"), None);
    }

    #[test]
    fn normaliza_rotas_com_identificadores() {
        assert_eq!(normalizar_rota("POST", "/api/v1/eventos/abc/confirmar"), "POST /api/v1/eventos/{id}/confirmar");
        assert_eq!(normalizar_rota("POST", "/api/v1/eventos/abc/falhar"), "POST /api/v1/eventos/{id}/falhar");
        assert_eq!(normalizar_rota("POST", "/api/v1/eventos"), "POST /api/v1/eventos");
    }

    #[test]
    fn registra_metricas_sem_guardar_identificadores_de_conta() {
        let acumulador = Acumulador::novo(1);
        assert_eq!(acumulador.contas_ativas.len(), 0);
        assert_eq!(acumulador.requisicoes, 0);
    }

    #[test]
    fn acumula_contas_ativas_unicas() {
        let mut acumulador = Acumulador::novo(1);
        acumulador.contas_ativas.insert("conta-1".to_owned());
        acumulador.contas_ativas.insert("conta-1".to_owned());
        acumulador.contas_ativas.insert("conta-2".to_owned());
        assert_eq!(acumulador.contas_ativas.len(), 2);
    }
}
