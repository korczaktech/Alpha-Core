//! Fundação da biblioteca do Alpha Core.
//!
//! Os módulos de gateway, eventos, sincronização, telemetria e identidade
//! serão introduzidos nas fases correspondentes do roadmap.

/// Nome canônico do serviço.
pub const SERVICE_NAME: &str = "alpha-core";

/// Versão inicial do pacote.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    use super::{SERVICE_NAME, VERSION};

    #[test]
    fn service_name_is_stable() {
        assert_eq!(SERVICE_NAME, "alpha-core");
    }

    #[test]
    fn package_version_is_available() {
        assert!(!VERSION.trim().is_empty());
    }
}
