# Alpha Core — Console temporário

Website estático de supervisão técnica. A estrutura e os contratos de API são públicos; telemetria, saúde privada e operações administrativas exigem sessão de fundador e assinatura Ed25519 V1.

## Login

O console autentica diretamente em `POST /api/v1/identidades/login`. Informe URL da API, versão permitida, identificador da chave e, na primeira utilização neste navegador, a semente privada Ed25519 de 32 bytes em Base64. O JWT não é colado manualmente: o Alpha Core valida a assinatura Ed25519, o vínculo entre chave e fundador no MongoDB e emite um JWT de uma hora.

A semente é importada pelo Web Crypto como `CryptoKey` não exportável e armazenada no IndexedDB do navegador. O JWT fica no `sessionStorage`; a semente bruta não é armazenada como texto nem enviada ao servidor. Ao desconectar, o console remove a chave local e a sessão.

## Primeira ativação ou recuperação

Execute localmente:

    cargo run --release -- gerar-chave-recuperacao
    cargo run --release -- gerar-credencial-recuperacao

Cole no formulário de recuperação o identificador da chave, a chave pública, a semente privada e a credencial de uso único. O console verifica localmente se a chave pública corresponde à semente privada antes de enviar a recuperação. A credencial de recuperação não é persistida pelo navegador. Após a recuperação, a chave fica vinculada ao sujeito fundador e o servidor revoga as chaves e sessões administrativas anteriores.

A chave privada do fundador nunca é enviada à API nem armazenada no MongoDB. O aplicativo Android definitivo deve manter a chave no Android Keystore; esta console web é apenas uma ferramenta temporária.

O navegador precisa suportar Web Crypto Ed25519 e IndexedDB com suporte a `CryptoKey` não exportável.

## Limites de observabilidade

- Telemetria, saúde privada, auditoria e gestão de identidades usam endpoints administrativos existentes.\n- A página Governança consulta `POST /api/v1/privado/governanca/configuracao`, exibindo políticas não secretas, versões autorizadas, origens CORS e contagens agregadas do cofre MongoDB.
- Eventos e Delta Sync não possuem endpoint administrativo de leitura global. As páginas descrevem contratos e limites reais, sem inventar filas, entregas ou cursores.
- Heartbeat representa o estado declarado pelo cliente e expira após 180 segundos.
- ML-DSA-65 não está implementado nem habilitado.

## CORS e assinatura de respostas

As origens autorizadas ficam no documento `configuracao_sistema` do MongoDB, no campo `origens_permitidas`. A origem atual do console deve ser cadastrada sem caminho de página. O console assina requisições com Ed25519 V1. Nesta versão, a interface ainda não verifica criptograficamente as assinaturas das respostas do servidor; essa validação deve ser concluída antes de tratar o console como ferramenta administrativa definitiva.
