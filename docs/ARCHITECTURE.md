# Arquitetura inicial — Alpha Core

## Princípios

1. O Alpha Core é implementado em Rust.
2. Os aplicativos K-HUB não estabelecem comunicação direta entre si.
3. Eventos, autorização e sincronização passam pelo Alpha Core.
4. O backend coordena operações e metadados; não renderiza documentos nem calcula planilhas.
5. Arquivos binários pesados não devem ser armazenados no MongoDB.
6. Endpoints administrativos e telemetria privada são isolados das APIs públicas.
7. Segredos nunca são armazenados no código-fonte ou em arquivos versionados.

## Módulos previstos

| Módulo | Fase | Responsabilidade |
|---|---:|---|
| Porteiro / Gateway | 1 | Entrada HTTP, validação, autenticação, autorização, rate limit e política de versões — implementação inicial criada |
| Roteador de Eventos | 2 | Publicação, assinatura, persistência e entrega de eventos |
| Delta Sync | 3 | Cursores e entrega incremental de alterações |
| Telemetria Privada | 4 | Métricas agregadas, saúde e auditoria |
| Cofre de Identidade | 5 | Identidades, chaves, rotação e segurança avançada |

## Limites de responsabilidade

- O cliente mantém os motores de domínio próprios de cada aplicativo.
- O Alpha Core valida e coordena requisições, eventos e sincronização.
- O MongoDB Atlas persiste metadados, eventos, deltas e métricas agregadas.
- O aplicativo Android administrativo consome endpoints privados autenticados.
- O website temporário é uma ferramenta de teste, não um painel público de telemetria.

## Implantação e recursos

A arquitetura inicial prevê Render Free e MongoDB Atlas Free. Os limites de CPU, memória, armazenamento, conexões e disponibilidade devem ser confirmados no momento da implantação e medidos em testes. Não são tratados como garantias permanentes da plataforma.

## Estado desta fase

Esta documentação define os limites e responsabilidades. A implementação dos cinco módulos começa nas fases 1 a 5. A Fase 0 não expõe endpoints nem declara o serviço operacional.
