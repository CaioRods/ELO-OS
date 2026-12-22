<div align="center">

<img width="100%" src="https://capsule-render.vercel.app/api?type=waving&height=200&color=0:050608,35:17191D,70:454A52,100:9EA4AD&text=Elo&fontColor=FFFFFF&fontSize=70&fontAlignY=38&desc=Uma%20linguagem%20de%20programa%C3%A7%C3%A3o%20pr%C3%B3pria%2C%20feita%20em%20Rust&descAlignY=58&descSize=18" alt="Elo">

### Linguagem de programação, interpretador, máquina virtual e interface gráfica, tudo do zero

<p>
  <img src="https://img.shields.io/badge/Rust-000000?style=for-the-badge&logo=rust&logoColor=white" alt="Rust">
  <img src="https://img.shields.io/badge/WGSL-GPU-5A29E4?style=for-the-badge" alt="WGSL">
  <img src="https://img.shields.io/badge/winit-UI-444444?style=for-the-badge" alt="winit">
  <img src="https://img.shields.io/badge/vers%C3%A3o-0.5-9EA4AD?style=for-the-badge" alt="Versão 0.5">
</p>

<a href="#-sobre">Sobre</a> •
<a href="#-a-linguagem">A linguagem</a> •
<a href="#%EF%B8%8F-como-funciona">Como funciona</a> •
<a href="#-como-rodar">Como rodar</a> •
<a href="spec/ELO.md">Especificação</a>

</div>

---

## 📌 Sobre

**Elo** é uma linguagem de programação criada do zero, com sintaxe limpa baseada em indentação, tipos verificados antes de rodar e recursos que outras linguagens só têm com bibliotecas, como agendamento e reação a mudanças.

Ela é a base do **Elo OS**, um sistema focado em conexão entre computadores, celulares e casa inteligente. O plano completo está em [PLANO.md](PLANO.md).

## 💬 A linguagem

```elo
let name = "Caio"
var count = 0

fn greet(who: Text) -> Text
    return "Hello, {who}! Welcome to Elo."

print(greet(name))

fn fib(n: Num) -> Num
    if n < 2
        return n
    return fib(n - 1) + fib(n - 2)

print("fib(20) = {fib(20)}")

// casa inteligente: reage, agenda e repete sem biblioteca nenhuma
when temperature > 28
    print("too hot ({temperature}°C) → casa.bedroom.ac.on(temp: 23)")

after 3 min
    print("LED blue, AC at 24")

every 10 min times 2
    temperature -= 2
    print("sensor: {temperature}°C")
```

| Recurso | Exemplo |
|---|---|
| Variáveis e funções | `let`, `var`, `fn`, `if/else`, `while`, `return` |
| Texto com interpolação | `"Olá, {nome}!"` |
| ⏱️ Agendamento nativo | `after 3 min`, `every 10 sec times 3` |
| ⚡ Reação a mudanças | `when temperatura > 28` |
| Tipos compostos | structs com métodos, enums + `match`, listas, mapas, faixas, `for in` |
| Closures e opcionais | `{ x in x * 2 }`, `$0`, `?.`, `??` |
| ✅ Checagem de tipos | `elo check` lista todos os erros de uma vez, com dica |
| 🤖 Saída para IA | erros em `--json` |
| 🖼️ Telas declarativas | `view`, `state`, `$binding`, no estilo SwiftUI |

## ⚙️ Como funciona

```
código .elo ──► lexer ──► parser ──► AST ──► checagem de tipos
                                              │
                         ┌────────────────────┴────────────────────┐
                         ▼                                         ▼
                interpretador (árvore)              máquina virtual de bytecode
                                                     (até 12× mais rápida)
```

```
ELO-OS/
├── compiler/   → lexer, parser, AST, checagem de tipos, interpretador e VM (Rust)
├── ui/         → ELO UI: interface declarativa renderizada na GPU, com shader de vidro (WGSL)
├── examples/   → programas de exemplo (hello, tour, benchmark, telas)
└── spec/       → especificação completa da linguagem
```

São cerca de **5.600 linhas de Rust** só no compilador, sem gerador de parser nem framework de linguagem.

## 🚀 Como rodar

```bash
cd compiler
cargo build --release
target/release/elo run ../examples/hello.elo
target/release/elo run ../examples/bench.elo --fast   # roda na máquina virtual
target/release/elo check ../examples/tour.elo         # só checa os tipos
```

Interface gráfica:

```bash
cd ui
cargo run --release -- --app ../examples/bedroom_ui.elo
```

📖 Referência completa em **[spec/ELO.md](spec/ELO.md)** e tour guiado em `examples/tour.elo`.

---

<div align="center">

### 👨‍💻 Autor

**Desenvolvido por [Caio Victor Rodrigues](https://github.com/CaioRods)**
<br>
Estudante de Sistemas de Informação e ADS · CRdevs

<a href="https://github.com/CaioRods"><img src="https://img.shields.io/badge/GitHub-CaioRods-181717?style=for-the-badge&logo=github&logoColor=white" alt="GitHub de Caio Rodrigues"></a>

<img width="100%" src="https://capsule-render.vercel.app/api?type=waving&height=100&section=footer&color=0:050608,35:17191D,70:454A52,100:9EA4AD" alt="">

</div>
