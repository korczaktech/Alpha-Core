use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Signer, SigningKey};
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use sha2::{Digest, Sha256};

use crate::configuracao::Configuracao;
use crate::modelos::DadosToken;

pub fn validar_token(token: &str, configuracao: &Configuracao) -> Result<DadosToken, String> {
    let mut validacao = Validation::new(Algorithm::HS256);
    validacao.set_issuer(&[configuracao.emissor_token.as_str()]);
    validacao.set_audience(&[configuracao.audiencia_token.as_str()]);
    validacao.validate_exp = true;
    validacao.leeway = 0;

    let dados = decode::<DadosToken>(token, &DecodingKey::from_secret(&configuracao.segredo_token), &validacao)
        .map_err(|_| "Token ausente, invalido ou expirado".to_owned())?;

    if dados.claims.sujeito.trim().is_empty()
        || dados.claims.aplicativo.trim().is_empty()
        || dados.claims.identificador_chave.trim().is_empty()
        || dados.claims.permissoes.is_empty()
    {
        return Err("Token sem identidade ou permissoes validas".to_owned());
    }
    if let Some(identificador) = &dados.claims.identificador_token
        && (identificador.len() < 16
            || identificador.len() > 128
            || !identificador
                .bytes()
                .all(|caractere| caractere.is_ascii_alphanumeric() || matches!(caractere, b'.' | b'_' | b'-')))
    {
        return Err("Identificador unico do token invalido".to_owned());
    }
    let agora = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |duracao| duracao.as_secs());
    if dados.claims.expira_em > agora.saturating_add(31_536_000) {
        return Err("Validade do token ultrapassa 365 dias".to_owned());
    }

    Ok(dados.claims)
}

pub fn validar_assinatura(
    configuracao: &Configuracao,
    aplicativo: &str,
    identificador_chave: &str,
    assinatura_texto: &str,
    conteudo_assinado: &[u8],
) -> Result<(), String> {
    let chave = configuracao
        .chaves_aplicativos
        .get(aplicativo)
        .and_then(|chaves| chaves.get(identificador_chave))
        .ok_or_else(|| "Chave publica nao cadastrada".to_owned())?;

    let bytes_assinatura = STANDARD.decode(assinatura_texto).map_err(|_| "Assinatura em formato invalido".to_owned())?;

    let assinatura = Signature::from_slice(&bytes_assinatura).map_err(|_| "Assinatura com tamanho invalido".to_owned())?;

    chave
        .verify_strict(conteudo_assinado, &assinatura)
        .map_err(|_| "Assinatura nao confere".to_owned())
}

#[derive(Clone, Copy)]
pub struct PartesAssinatura<'a> {
    pub metodo: &'a str,
    pub caminho: &'a str,
    pub aplicativo: &'a str,
    pub versao: &'a str,
    pub identificador_chave: &'a str,
    pub data: &'a str,
    pub nonce: &'a str,
    pub token: &'a str,
}

pub fn montar_conteudo_assinado(partes: PartesAssinatura<'_>, corpo: &[u8]) -> Vec<u8> {
    let resumo_corpo = Sha256::digest(corpo);
    let resumo_token = Sha256::digest(partes.token.as_bytes());
    let resumo_corpo_texto = hex::encode(resumo_corpo);
    let resumo_token_texto = hex::encode(resumo_token);
    format!(
        "ALPHA-CORE-REQUEST-V1\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        partes.metodo,
        partes.caminho,
        partes.aplicativo,
        partes.versao,
        partes.identificador_chave,
        partes.data,
        partes.nonce,
        resumo_token_texto,
        resumo_corpo_texto
    )
    .into_bytes()
}

pub fn montar_conteudo_assinado_legado(partes: PartesAssinatura<'_>, corpo: &[u8]) -> Vec<u8> {
    let resumo_corpo = Sha256::digest(corpo);
    let resumo_token = Sha256::digest(partes.token.as_bytes());
    format!(
        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
        partes.metodo,
        partes.caminho,
        partes.aplicativo,
        partes.versao,
        partes.identificador_chave,
        partes.data,
        partes.nonce,
        hex::encode(resumo_token),
        hex::encode(resumo_corpo)
    )
    .into_bytes()
}

pub fn montar_conteudo_resposta_assinada(metodo: &str, caminho: &str, identificador_chave: &str, status: u16, nonce: &str, corpo: &[u8]) -> Vec<u8> {
    let resumo_corpo = Sha256::digest(corpo);
    format!(
        "ALPHA-CORE-RESPONSE-V1\nEd25519\n{}\n{}\n{}\n{}\n{}\n{}",
        identificador_chave,
        metodo,
        caminho,
        status,
        nonce,
        hex::encode(resumo_corpo)
    )
    .into_bytes()
}

pub fn assinar_resposta(configuracao: &Configuracao, metodo: &str, caminho: &str, status: u16, nonce: &str, corpo: &[u8]) -> Option<String> {
    let bytes = configuracao.chave_privada_servidor.as_ref()?;
    let chave = SigningKey::from_bytes(bytes);
    let conteudo = montar_conteudo_resposta_assinada(metodo, caminho, &configuracao.identificador_chave_servidor, status, nonce, corpo);
    Some(STANDARD.encode(chave.sign(&conteudo).to_bytes()))
}

pub fn chave_publica_servidor(configuracao: &Configuracao) -> Option<String> {
    let bytes = configuracao.chave_privada_servidor.as_ref()?;
    let chave = SigningKey::from_bytes(bytes);
    Some(STANDARD.encode(chave.verifying_key().to_bytes()))
}

pub fn data_dentro_da_validade(data: i64, agora: i64, tolerancia: u64) -> bool {
    data.abs_diff(agora) <= tolerancia
}

pub fn validade_nonce(tolerancia: u64) -> Duration {
    Duration::from_secs(tolerancia.saturating_mul(2))
}

#[cfg(test)]
mod testes {
    use super::*;
    use base64::engine::general_purpose::STANDARD;
    use ed25519_dalek::{Signer, SigningKey};
    use jsonwebtoken::{Algorithm, EncodingKey, Header, encode};
    use std::collections::{HashMap, HashSet};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn configuracao_com_chave(chave: &SigningKey) -> Configuracao {
        let mut chaves = HashMap::new();
        chaves.insert("instalacao-1".to_owned(), chave.verifying_key());

        let mut aplicativos = HashMap::new();
        aplicativos.insert("acta".to_owned(), chaves);

        Configuracao {
            mongodb_uri: "mongodb://localhost:27017".to_owned(),
            mongodb_banco: "alpha_core_teste".to_owned(),
            url_api_publica: "https://api.alphacore.korczaktech.com.br".to_owned(),
            endereco: "127.0.0.1:8080".parse().unwrap(),
            nivel_log: "info".to_owned(),
            confiar_ip_encaminhado: false,
            segredo_token: b"segredo-de-teste-com-mais-de-32-bytes".to_vec(),
            emissor_token: "korczaktech".to_owned(),
            audiencia_token: "alpha-core".to_owned(),
            versoes_aplicativos: HashMap::new(),
            chaves_aplicativos: aplicativos,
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
            identificador_chave_servidor: "alpha-core-teste".to_owned(),
            chave_privada_servidor: None,
        }
    }

    #[test]
    fn valida_assinatura_ed25519() {
        let chave = SigningKey::from_bytes(&[7_u8; 32]);
        let configuracao = configuracao_com_chave(&chave);
        let conteudo = montar_conteudo_assinado(
            PartesAssinatura {
                metodo: "POST",
                caminho: "/api/v1/gateway/verificar",
                aplicativo: "acta",
                versao: "1.0.0",
                identificador_chave: "instalacao-1",
                data: "100",
                nonce: "nonce-1",
                token: "token-teste",
            },
            b"{}",
        );
        let assinatura = chave.sign(&conteudo);
        let assinatura_texto = STANDARD.encode(assinatura.to_bytes());

        assert!(validar_assinatura(&configuracao, "acta", "instalacao-1", &assinatura_texto, &conteudo).is_ok());
    }

    #[test]
    fn rejeita_assinatura_alterada() {
        let chave = SigningKey::from_bytes(&[8_u8; 32]);
        let configuracao = configuracao_com_chave(&chave);
        let assinatura = STANDARD.encode([0_u8; 64]);

        assert!(validar_assinatura(&configuracao, "acta", "instalacao-1", &assinatura, b"conteudo").is_err());
    }

    #[test]
    fn rejeita_assinatura_de_aplicativo_desconhecido() {
        let chave = SigningKey::from_bytes(&[9_u8; 32]);
        let configuracao = configuracao_com_chave(&chave);

        assert!(validar_assinatura(&configuracao, "desconhecido", "instalacao-1", "", b"").is_err());
    }

    #[test]
    fn identifica_data_fora_da_janela() {
        assert!(data_dentro_da_validade(1_000, 1_100, 100));
        assert!(!data_dentro_da_validade(1_000, 1_101, 100));
    }

    #[test]
    fn valida_token_jwt_ativo() {
        let chave = SigningKey::from_bytes(&[10_u8; 32]);
        let configuracao = configuracao_com_chave(&chave);
        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let dados = DadosToken {
            sujeito: "conta-teste".to_owned(),
            aplicativo: "acta".to_owned(),
            identificador_chave: "instalacao-1".to_owned(),
            permissoes: vec!["gateway:acessar".to_owned()],
            expira_em: agora + 120,
            emissor: "korczaktech".to_owned(),
            audiencia: "alpha-core".to_owned(),
            plano: None,
            identificador_token: None,
        };
        let token = encode(&Header::new(Algorithm::HS256), &dados, &EncodingKey::from_secret(&configuracao.segredo_token)).unwrap();

        assert!(validar_token(&token, &configuracao).is_ok());
    }

    #[test]
    fn rejeita_token_jwt_expirado() {
        let chave = SigningKey::from_bytes(&[11_u8; 32]);
        let configuracao = configuracao_com_chave(&chave);
        let agora = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs();
        let dados = DadosToken {
            sujeito: "conta-teste".to_owned(),
            aplicativo: "acta".to_owned(),
            identificador_chave: "instalacao-1".to_owned(),
            permissoes: vec!["gateway:acessar".to_owned()],
            expira_em: agora.saturating_sub(120),
            emissor: "korczaktech".to_owned(),
            audiencia: "alpha-core".to_owned(),
            plano: None,
            identificador_token: None,
        };
        let token = encode(&Header::new(Algorithm::HS256), &dados, &EncodingKey::from_secret(&configuracao.segredo_token)).unwrap();

        assert!(validar_token(&token, &configuracao).is_err());
    }

    #[test]
    fn assina_resposta_do_servidor_com_ed25519() {
        let chave = SigningKey::from_bytes(&[13_u8; 32]);
        let mut configuracao = configuracao_com_chave(&chave);
        configuracao.chave_privada_servidor = Some([13_u8; 32]);
        let corpo = br#"{"estado":"operacional"}"#;
        let conteudo = montar_conteudo_resposta_assinada("POST", "/api/v1/eventos", "alpha-core-teste", 200, "nonce-1234567890", corpo);
        let assinatura_texto = assinar_resposta(&configuracao, "POST", "/api/v1/eventos", 200, "nonce-1234567890", corpo).unwrap();
        let assinatura = Signature::from_slice(&STANDARD.decode(assinatura_texto).unwrap()).unwrap();
        assert!(chave.verifying_key().verify_strict(&conteudo, &assinatura).is_ok());
        assert!(chave_publica_servidor(&configuracao).is_some());
    }

    #[test]
    fn preserva_canonizacao_anterior_durante_migracao() {
        let partes = PartesAssinatura {
            metodo: "POST",
            caminho: "/rota",
            aplicativo: "acta",
            versao: "1.0.0",
            identificador_chave: "instalacao-1",
            data: "100",
            nonce: "nonce",
            token: "token",
        };
        let conteudo = montar_conteudo_assinado_legado(partes, b"{}");
        let token = hex::encode(Sha256::digest(b"token"));
        let corpo = hex::encode(Sha256::digest(b"{}"));
        let esperado = format!("POST\n/rota\nacta\n1.0.0\ninstalacao-1\n100\nnonce\n{token}\n{corpo}");
        assert_eq!(conteudo, esperado.as_bytes());
    }

    #[test]
    fn separa_assinaturas_de_requisicao_e_resposta() {
        let partes = PartesAssinatura {
            metodo: "POST",
            caminho: "/rota",
            aplicativo: "acta",
            versao: "1.0.0",
            identificador_chave: "instalacao-1",
            data: "100",
            nonce: "nonce",
            token: "token",
        };
        let requisicao = montar_conteudo_assinado(partes, b"{}");
        let resposta = montar_conteudo_resposta_assinada("POST", "/rota", "alpha-core-teste", 200, "nonce", b"{}");
        assert!(requisicao.starts_with(b"ALPHA-CORE-REQUEST-V1\n"));
        assert!(resposta.starts_with(b"ALPHA-CORE-RESPONSE-V1\n"));
        assert_ne!(requisicao, resposta);
    }

    #[test]
    fn conteudo_assinado_muda_com_o_corpo() {
        let partes = PartesAssinatura {
            metodo: "POST",
            caminho: "/rota",
            aplicativo: "acta",
            versao: "1.0.0",
            identificador_chave: "instalacao-1",
            data: "100",
            nonce: "nonce",
            token: "token",
        };
        let primeiro = montar_conteudo_assinado(partes, b"um");
        let segundo = montar_conteudo_assinado(partes, b"dois");

        assert_ne!(primeiro, segundo);
    }
}
