use serde::Serialize;

pub const VERSAO_PROTOCOLO_ASSINATURA: u16 = 1;

#[derive(Clone, Debug, Serialize)]
pub struct PerfilCriptografico {
    pub protocolo_assinatura: u16,
    pub assinatura_aplicativo_servidor: &'static str,
    pub assinatura_servidor_aplicativo: &'static str,
    pub hash: &'static str,
    pub separacao_de_dominio: bool,
    pub assinatura_legada_aceita: bool,
    pub pos_quantica: &'static str,
    pub algoritmos_pos_quanticos_planejados: Vec<&'static str>,
}

pub fn consultar_perfil(assinatura_servidor_configurada: bool, assinatura_legada_aceita: bool) -> PerfilCriptografico {
    PerfilCriptografico {
        protocolo_assinatura: VERSAO_PROTOCOLO_ASSINATURA,
        assinatura_aplicativo_servidor: "Ed25519",
        assinatura_servidor_aplicativo: if assinatura_servidor_configurada { "Ed25519" } else { "nao_configurada" },
        hash: "SHA-256",
        separacao_de_dominio: true,
        assinatura_legada_aceita,
        pos_quantica: "preparada_nao_habilitada",
        algoritmos_pos_quanticos_planejados: vec!["ML-DSA-65"],
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn informa_algoritmos_ativos_e_estado_pos_quantico_sem_fingir_suporte() {
        let perfil = consultar_perfil(false, true);
        assert_eq!(perfil.protocolo_assinatura, 1);
        assert_eq!(perfil.assinatura_aplicativo_servidor, "Ed25519");
        assert_eq!(perfil.assinatura_servidor_aplicativo, "nao_configurada");
        assert!(perfil.assinatura_legada_aceita);
        assert_eq!(perfil.pos_quantica, "preparada_nao_habilitada");
        assert_eq!(perfil.algoritmos_pos_quanticos_planejados, vec!["ML-DSA-65"]);
    }
}
