use std::collections::HashSet;

use http::HeaderValue;
use mongodb::Client;
use mongodb::bson::doc;
use serde::{Deserialize, Serialize};

use crate::configuracao::Configuracao;

#[derive(Clone, Debug, Deserialize, Serialize)]
struct DocumentoConfiguracaoCentral {
    #[serde(rename = "_id")]
    id: String,
    #[serde(default)]
    url_api_publica: Option<String>,
    emissor_token: String,
    audiencia_token: String,
    confiar_ip_encaminhado: bool,
    origens_permitidas: Vec<String>,
    limite_por_ip: u32,
    limite_por_conta: u32,
    janela_limite_segundos: u64,
    tamanho_maximo_corpo: usize,
    tolerancia_assinatura_segundos: u64,
    aceitar_assinatura_legada: bool,
    aplicativo_administrativo: String,
    sujeitos_fundadores: HashSet<String>,
    intervalo_telemetria_segundos: u64,
    retencao_telemetria_dias: u64,
}

pub async fn carregar_ou_migrar(cliente: &Client, configuracao: &mut Configuracao) -> Result<(), String> {
    let banco = cliente.database(&configuracao.mongodb_banco);
    let colecao = banco.collection::<DocumentoConfiguracaoCentral>("configuracao_sistema");
    let mut documento = match colecao
        .find_one(doc! { "_id": "principal" })
        .await
        .map_err(|erro| format!("Falha ao consultar configuracao central no MongoDB: {erro}"))?
    {
        Some(documento) => documento,
        None => {
            let documento = DocumentoConfiguracaoCentral {
                id: "principal".to_owned(),
                url_api_publica: Some(configuracao.url_api_publica.clone()),
                emissor_token: configuracao.emissor_token.clone(),
                audiencia_token: configuracao.audiencia_token.clone(),
                confiar_ip_encaminhado: configuracao.confiar_ip_encaminhado,
                origens_permitidas: configuracao
                    .origens_permitidas
                    .iter()
                    .filter_map(|origem| origem.to_str().ok().map(str::to_owned))
                    .collect(),
                limite_por_ip: configuracao.limite_por_ip,
                limite_por_conta: configuracao.limite_por_conta,
                janela_limite_segundos: configuracao.janela_limite_segundos,
                tamanho_maximo_corpo: configuracao.tamanho_maximo_corpo,
                tolerancia_assinatura_segundos: configuracao.tolerancia_assinatura_segundos,
                aceitar_assinatura_legada: configuracao.aceitar_assinatura_legada,
                aplicativo_administrativo: configuracao.aplicativo_administrativo.clone(),
                sujeitos_fundadores: configuracao.sujeitos_fundadores.clone(),
                intervalo_telemetria_segundos: configuracao.intervalo_telemetria_segundos,
                retencao_telemetria_dias: configuracao.retencao_telemetria_dias,
            };
            match colecao.insert_one(documento.clone()).await {
                Ok(_) => documento,
                Err(erro) if erro.to_string().contains("E11000") => colecao
                    .find_one(doc! { "_id": "principal" })
                    .await
                    .map_err(|falha| format!("Falha ao recuperar configuracao central concorrente: {falha}"))?
                    .ok_or_else(|| "Configuracao central nao foi criada".to_owned())?,
                Err(erro) => return Err(format!("Falha ao migrar configuracao para MongoDB: {erro}")),
            }
        }
    };

    if documento.id != "principal" {
        return Err("Identificador da configuracao central invalido".to_owned());
    }

    let url_api_publica = documento.url_api_publica.clone().unwrap_or_else(|| configuracao.url_api_publica.clone());
    if !url_api_publica.starts_with("https://") {
        return Err("URL publica da API precisa usar HTTPS".to_owned());
    }
    if documento.url_api_publica.is_none() {
        colecao
            .update_one(
                doc! { "_id": "principal", "url_api_publica": { "$exists": false } },
                doc! { "$set": { "url_api_publica": &url_api_publica } },
            )
            .await
            .map_err(|erro| format!("Falha ao migrar URL publica da API para MongoDB: {erro}"))?;
    }
    configuracao.url_api_publica = url_api_publica;

    configuracao.emissor_token = documento.emissor_token;
    configuracao.audiencia_token = documento.audiencia_token;
    configuracao.confiar_ip_encaminhado = documento.confiar_ip_encaminhado;
    configuracao.origens_permitidas = documento
        .origens_permitidas
        .into_iter()
        .map(|origem| {
            if !origem.starts_with("https://") && !origem.starts_with("http://") {
                return Err(format!("Origem CORS invalida na configuracao central: {origem}"));
            }
            HeaderValue::from_str(&origem).map_err(|erro| format!("Origem CORS invalida na configuracao central: {erro}"))
        })
        .collect::<Result<Vec<_>, _>>()?;
    configuracao.limite_por_ip = documento.limite_por_ip;
    configuracao.limite_por_conta = documento.limite_por_conta;
    configuracao.janela_limite_segundos = documento.janela_limite_segundos;
    configuracao.tamanho_maximo_corpo = documento.tamanho_maximo_corpo;
    configuracao.tolerancia_assinatura_segundos = documento.tolerancia_assinatura_segundos;
    configuracao.aceitar_assinatura_legada = documento.aceitar_assinatura_legada;
    configuracao.aplicativo_administrativo = documento.aplicativo_administrativo;
    configuracao.sujeitos_fundadores = documento.sujeitos_fundadores;
    configuracao.intervalo_telemetria_segundos = documento.intervalo_telemetria_segundos;
    configuracao.retencao_telemetria_dias = documento.retencao_telemetria_dias;
    configuracao.chave_privada_servidor = None;

    Ok(())
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn cifra_e_decifra_segredo_jwt() {
        let segredo = b"segredo-jwt-de-teste-com-tamanho-suficiente";
        let uri = "mongodb+srv://usuario:senha@cluster.example.net/Alphacore";
        let cifrado = cifrar_segredo(segredo, uri).unwrap();
        assert_ne!(cifrado, STANDARD.encode(segredo));
        assert_eq!(decifrar_segredo(&cifrado, uri).unwrap(), segredo);
    }

    #[test]
    fn rejeita_segredo_jwt_cifrado_com_uri_diferente() {
        let segredo = b"segredo-jwt-de-teste-com-tamanho-suficiente";
        let uri = "mongodb+srv://usuario:senha@cluster-a.example.net";
        let cifrado = cifrar_segredo(segredo, uri).unwrap();
        assert!(decifrar_segredo(&cifrado, "mongodb+srv://usuario:outra-senha@cluster-a.example.net").is_err());
    }

    #[test]
    fn rejeita_pacote_cifrado_adulterado() {
        let segredo = b"segredo-jwt-de-teste-com-tamanho-suficiente";
        let uri = "mongodb+srv://usuario:senha@cluster.example.net";
        let mut pacote = STANDARD.decode(cifrar_segredo(segredo, uri).unwrap()).unwrap();
        let ultimo = pacote.len() - 1;
        pacote[ultimo] ^= 0x01;
        assert!(decifrar_segredo(&STANDARD.encode(pacote), uri).is_err());
    }
}
