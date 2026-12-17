# Alpha Core — Console temporário

Website estático de supervisão técnica. A estrutura e os contratos de API são públicos; telemetria, saúde privada e operações administrativas exigem JWT de fundador e assinatura Ed25519 V1.

## Conexão
Informe URL da API, aplicativo administrativo, versão permitida, `chave_id` do JWT, JWT e semente privada Ed25519 de 32 bytes em Base64 correspondente à chave pública cadastrada. As credenciais permanecem no `sessionStorage` da sessão atual. A chave privada é usada localmente via Web Crypto e não é enviada ao servidor. Nunca informe a chave privada do servidor.

O navegador precisa suportar Web Crypto Ed25519. Configure CORS no Alpha Core para a origem exata do GitHub Pages e permita os cabeçalhos usados pelo protocolo V1.

## Limites de observabilidade

- Telemetria, saúde privada, auditoria e gestão de identidades usam endpoints administrativos existentes.
- Eventos e Delta Sync não possuem endpoint administrativo de leitura global. As páginas descrevem contratos e limites reais, sem inventar filas, entregas ou cursores.
- Heartbeat representa o estado declarado pelo cliente e expira após 180 segundos.
- ML-DSA-65 não está implementado nem habilitado.


## CORS e assinatura de respostas

No Render, inclua a origem exata do GitHub Pages em ORIGENS_PERMITIDAS como lista JSON de origens, sem o caminho /Alpha-Core. Use o domínio efetivamente configurado no Pages. O console assina requisições com Ed25519 V1. Nesta versão, a interface ainda não verifica criptograficamente as assinaturas das respostas do servidor; essa validação deve ser concluída antes de tratar o console como ferramenta administrativa definitiva.
