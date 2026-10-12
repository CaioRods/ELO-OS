# Elo

Linguagem **Elo** e base do **Elo OS** (sistema focado em conexão, rodando sobre Linux).
Plano completo em [PLANO.md](PLANO.md).

## Estado atual — v0.1 (interpretador)

- Variáveis (`let` constante, `var` mutável), funções `fn`, `if/else`, `while`, `return`
- Texto com interpolação: `"Olá, {nome}!"`
- Agendamento nativo: `after 3 min`, `every 10 sec times 3`
- Reação a mudanças: `when temperatura > 28`
- Erros com dica e saída `--json` para IA

```
cd compiler
cargo build --release
target\release\elo run ..\examples\hello.elo
target\release\elo run ..\examples\bedroom.elo --fast
```

## Estrutura

```
compiler/   interpretador/compilador da Elo (Rust)
examples/   programas de exemplo
estudos/    código de terceiros só para estudo (não versionado)
```
