# Fase 1 — Porteiro, Gateway e Seguranca

## Objetivo

Disponibilizar uma entrada HTTP central para os aplicativos K-HUB, com verificacao de versao, autenticacao, assinatura digital, autorizacao e limitacao de requisicoes.

## Rotas

| Metodo | Rota | Protecao |
|---|---|---|
| GET | /saude | Publica, sem dados administrativos |
| POST | /api/v1/gateway/verificar | Token, assinatura, versao e limites |

## Ordem de validacao

1. Limite de tamanho do corpo.
2. Content-Type application/json.
3. Validacao de objeto JSON.
4. Limite de requisicoes por IP de conexao.
5. Identificacao do aplicativo.
6. Validacao da versao permitida.
7. Validacao do token JWT.
8. Correspondencia entre aplicativo e token.
9. Permissao gateway:acessar.
10. Correspondencia entre token e chave da instalacao.
11. Data da assinatura.
12. Identificador unico da requisicao.
13. Assinatura digital Ed25519.
14. Bloqueio de repeticao.
15. Limite de requisicoes por conta.

## Assinatura das requisicoes

O cliente assina os seguintes campos, nesta ordem, separados por quebra de linha:

- Metodo HTTP.
- Caminho e consulta da URL.
- Identificador do aplicativo.
- Versao do aplicativo.
- Identificador da chave de instalacao.
- Data Unix em segundos.
- Nonce unico.
- Resumo SHA-256 do token em hexadecimal.
- Resumo SHA-256 do corpo em hexadecimal.

A assinatura Ed25519 e enviada em Base64. A chave privada permanece no cliente. O servidor armazena somente chaves publicas identificadas por aplicativo e identificador de chave.

Cada instalacao deve possuir uma chave privada propria, protegida pelo armazenamento seguro do sistema operacional. Uma chave privada compartilhada e embutida em todos os binarios dos aplicativos nao e um segredo seguro.

## Token

O token JWT usa HS256 e exige:

- sub: identificador da conta.
- app: identificador do aplicativo.
- chave_id: identificador da chave publica Ed25519 vinculada a instalacao.
- permissoes: lista de permissoes.
- exp: expiracao.
- iss: emissor configurado.
- aud: audiencia configurada.

O token precisa conter a permissao gateway:acessar e o campo chave_id precisa corresponder ao cabecalho x-chave-id. Isso vincula a identidade autenticada a chave privada da instalacao.

## Variaveis obrigatorias

- CHAVE_TOKEN: segredo com pelo menos 32 bytes.
- VERSOES_APLICATIVOS: objeto JSON com as versoes permitidas por aplicativo.
- CHAVES_PUBLICAS_APLICATIVOS: objeto JSON com chaves Ed25519 publicas codificadas em Base64.

## Variaveis opcionais

- BIND_ADDR: endereco de escuta, padrao 0.0.0.0:10000.
- LOG_LEVEL: nivel de registro, padrao info.
- EMISSOR_TOKEN: emissor esperado do JWT.
- AUDIENCIA_TOKEN: audiencia esperada do JWT.
- ORIGENS_PERMITIDAS: lista JSON de origens CORS.
- LIMITE_REQUISICOES_IP: padrao 120 por janela.
- LIMITE_REQUISICOES_CONTA: padrao 60 por janela.
- JANELA_LIMITE_SEGUNDOS: padrao 60.
- TAMANHO_MAXIMO_CORPO_BYTES: padrao 65536.
- TOLERANCIA_ASSINATURA_SEGUNDOS: padrao 300.

## Codigos HTTP principais

| Codigo | Significado |
|---|---|
| 200 | Requisicao autorizada ou servico saudavel |
| 400 | Cabecalho, data ou nonce invalido |
| 401 | Token ou assinatura rejeitada |
| 403 | Aplicativo ou permissao nao autorizado |
| 409 | Nonce repetido |
| 413 | Corpo acima do limite |
| 426 | Versao do aplicativo bloqueada |
| 429 | Limite de requisicoes atingido |

## Limites e pontos de atencao

- O servidor usa o runtime Tokio de uma unica thread para reduzir o custo de execucao na infraestrutura de CPU limitada.
- Os contadores e nonces desta fase ficam em memoria. Reiniciar a instancia reinicia esses registros.
- Em multiplas instancias, os limites nao sao globais. Um armazenamento compartilhado podera ser considerado em uma fase posterior.
- O endereco de conexao e usado para o limite por IP. No Render, CONFIAR_IP_ENCAMINHADO ativa a leitura do cabecalho CF-Connecting-IP fornecido pela camada de entrada Cloudflare. Nao use X-Forwarded-For como fonte isolada de identidade de rede, pois valores anteriores da cadeia podem ser enviados pelo cliente.
- A protecao de nonce reduz repeticoes durante a janela configurada, mas nao substitui idempotencia de operacoes de negocio.
- As chaves publicas sao carregadas de configuracao de ambiente. Cadastro persistente, revogacao dinamica e rotacao automatizada ficam para a Fase 5.
- A rota de saude nao exige autenticacao e nao retorna telemetria privada.
- CORS nao substitui autenticacao, autorizacao ou assinatura.

## Implantacao

O Dockerfile gera um binario Rust otimizado e executa o processo com usuario sem privilegios. O render.yaml prepara o servico web e a verificacao de saude. Os segredos devem ser preenchidos no Render antes da implantacao.

## Criterios de aceite

- Compilacao de desenvolvimento e release.
- Formatacao Rust aprovada.
- Clippy sem avisos.
- Testes de tokens, assinaturas, nonce, limites e cabecalhos aprovados.
- Inicializacao recusada quando configuracoes de seguranca obrigatorias estiverem ausentes.
- Rota de saude acessivel.
- Rota protegida recusando requisicoes sem credenciais validas.
- Versoes nao permitidas retornando HTTP 426.
- Segredos ausentes do repositorio.
- CI concluida com sucesso.

A fase so pode ser marcada como validada depois que a CI executar todos os comandos e os testes de integracao forem realizados no ambiente de implantacao.
