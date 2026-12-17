# Ambiente e configuração

## Variáveis iniciais

| Variável | Uso | Obrigatória na Fase 0 |
|---|---|---|
| `APP_ENV` | Ambiente de execução | Não |
| `BIND_ADDR` | Endereço de bind planejado para o servidor | Não |
| `LOG_LEVEL` | Nível de log planejado | Não |
| `MONGODB_URI` | URI de conexão do MongoDB Atlas | Não |
| `MONGODB_DATABASE` | Nome do banco lógico | Não |

Os nomes acima são a convenção inicial. A validação e o carregamento efetivo serão implementados nas fases correspondentes.

## Desenvolvimento local

1. Instale Rust stable e Cargo.
2. Clone o repositório.
3. Copie `.env.example` para `.env`.
4. Preencha apenas configurações locais necessárias.
5. Execute os comandos de qualidade documentados no README.

## Segredos

- Nunca faça commit de `.env`, tokens, senhas, certificados privados ou URI com credenciais.
- Use variáveis protegidas do Render para segredos de produção.
- Use credenciais de menor privilégio para cada ambiente.
- Não exponha `MONGODB_URI` ao frontend, website de testes ou aplicativo Android.
- Não registre tokens, senhas ou dados sensíveis em logs.

## MongoDB Atlas

A conexão será implementada posteriormente. Na configuração do Atlas, usar usuário de banco dedicado, permissões mínimas, TLS e regras de rede restritivas compatíveis com a hospedagem. A URI real deve existir somente no ambiente de execução.

## Render

O serviço Render será configurado para executar o backend quando a Fase 1 fornecer um servidor HTTP com inicialização e health check. Não implantar o binário de fundação da Fase 0 como serviço web: ele não abre porta e termina imediatamente.
