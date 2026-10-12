# Elo

Linguagem **Elo** e base do **Elo OS** (sistema focado em conexão, rodando sobre Linux).
Plano completo em [PLANO.md](PLANO.md).

## Linguagem Elo — v0.5

Referência completa: [spec/ELO.md](spec/ELO.md) · tour: `examples/tour.elo`

## Recursos (interpretador)

- Variáveis (`let` constante, `var` mutável), funções `fn`, `if/else`, `while`, `return`
- Texto com interpolação: `"Olá, {nome}!"`
- Agendamento nativo: `after 3 min`, `every 10 sec times 3`
- Reação a mudanças: `when temperatura > 28`
- Erros com dica e saída `--json` para IA
- Structs com métodos e semântica de valor, enums + `match`, listas, mapas, faixas, `for in`
- Closures (`{ x in x * 2 }`, `$0`, closure no fim da chamada), opcionais (`?.`, `??`)
- Checagem de tipos antes de rodar (`elo check`): lista todos os erros de uma vez
- Máquina virtual de bytecode: até 12× mais rápida (`examples/bench.elo`)
- Telas no estilo SwiftUI (`view`, `state`, `$binding`): `elo-ui --app examples/bedroom_ui.elo`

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
