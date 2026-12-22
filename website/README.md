# Alpha Core — Console temporário

Website estático de supervisão técnica. Telemetria, governança e operações administrativas exigem sessão de fundador e assinatura Ed25519 V1.

## Perfil do fundador e login

O console consulta `GET /api/v1/identidades/perfil-fundador` para carregar do MongoDB a URL pública da API, o aplicativo administrativo, a versão cadastrada, o identificador da chave, a chave pública e o envelope cifrado da semente privada.

No login, a semente é desbloqueada localmente com uma senha exclusiva. O navegador deriva uma chave com PBKDF2-SHA-256 (600.000 iterações) e decifra o envelope com AES-256-GCM. A senha nunca é enviada à API. A semente é importada como `CryptoKey` não exportável e usada para assinar as requisições.

Se a semente for informada manualmente no formulário de login, o navegador valida sua correspondência com a chave pública, cifra a semente localmente e, depois do login, envia somente o envelope cifrado para `POST /api/v1/privado/identidades/semente`. A API exige a permissão `identidade:gerenciar` e persiste o envelope na chave ativa do fundador.

O JWT administrativo dura uma hora e fica no `sessionStorage`. A chave local não exportável fica no IndexedDB. A senha do cofre não é persistida.

## Primeira ativação ou recuperação

Execute localmente:

    cargo run --release -- gerar-chave-recuperacao
    cargo run --release -- gerar-credencial-recuperacao

No formulário de recuperação, informe a credencial de uso único, o novo identificador da chave, a chave pública, a semente privada e uma senha exclusiva de pelo menos 16 caracteres. O navegador verifica o par Ed25519 e cifra a semente antes de enviar o envelope com a recuperação.

A recuperação registra a nova chave e seu envelope cifrado no MongoDB dentro da transação de rotação. As chaves e sessões administrativas anteriores são revogadas. A senha do cofre precisa ser guardada pelo fundador; se for perdida, o envelope não poderá ser decifrado e será necessária nova recuperação.

A semente privada em texto puro nunca é enviada à API nem armazenada no MongoDB. O banco contém somente o envelope cifrado, salt, nonce, algoritmo e parâmetros do KDF. O aplicativo Android definitivo deverá manter a chave no Android Keystore; esta console web é uma ferramenta temporária.

## Estrutura de dados

- `configuracao_sistema`: URL pública da API, aplicativo administrativo, versões permitidas e políticas centrais.
- `identidades_fundadores`: sujeito fundador, aplicativo, permissões e estado.
- `identidades_chaves`: identificador da chave, chave pública, vínculo com o fundador e envelope cifrado da semente privada.

## Limites de observabilidade

- Telemetria, saúde privada, auditoria e gestão de identidades usam endpoints administrativos existentes.
- A página Governança consulta `POST /api/v1/privado/governanca/configuracao`, exibindo políticas não secretas, versões autorizadas, origens CORS e contagens agregadas do cofre MongoDB.
- Eventos e Delta Sync não possuem endpoint administrativo de leitura global. As páginas descrevem contratos e limites reais, sem inventar filas, entregas ou cursores.
- Heartbeat representa o estado declarado pelo cliente e expira após 180 segundos.
- ML-DSA-65 não está implementado nem habilitado.

## CORS e assinatura de respostas

As origens autorizadas ficam no documento `configuracao_sistema` do MongoDB, no campo `origens_permitidas`. A origem atual do console deve ser cadastrada sem caminho de página. O console assina requisições com Ed25519 V1. Nesta versão, a interface ainda não verifica criptograficamente as assinaturas das respostas do servidor; essa validação deve ser concluída antes de tratar o console como ferramenta administrativa definitiva.
