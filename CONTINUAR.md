# Elo OS — documento de continuidade

> Tudo o que foi decidido, construído e planejado até agora, para continuar o projeto em
> outro computador (ou com outra sessão de IA) sem perder nada.
> Última atualização: 12/10/2026 · Autor: Caio (caiovix2@gmail.com) com Claude.

---

## 1. A visão

**Elo OS** é um sistema operacional completo, instalável por pendrive/SSD como Windows e macOS,
para usar no dia a dia. Três pilares:

1. **Conexão** — o foco do sistema. Integra-se com Mac, Windows e celulares (arquivos,
   notificações, área de transferência, janelas remotas) e controla a casa: ar-condicionado,
   LEDs, TV, Alexa/Siri, qualquer aparelho.
2. **IA própria** que opera o computador inteiro, com permissões explícitas, histórico e
   "desfazer". Exemplos: "liga o ar daqui 25 min no máximo", "LED do quarto azul e ar no 24
   daqui 3 min".
3. **Linguagem Elo** — linguagem nova, legível como Swift, fácil para IAs escreverem, rápida e
   leve. Telas no estilo SwiftUI (**ELO UI**).

Visual: o padrão de acabamento da Apple (vidro, degradês leves, animações com mola), mas com
**identidade própria**. Nada de copiar ícones, fontes SF ou wallpapers da Apple.

## 2. Preferências e decisões do Caio (importante para quem continuar)

- Responder **sempre em português do Brasil**. A interface do sistema está em inglês por ora.
- Commits com nomes simples em português (ex.: "Primeiro commit"); **push só com aprovação**.
- **Não capturar a tela inteira** do PC dele (já pegou o WhatsApp uma vez). Só capturar a janela
  do app quando ela estiver na frente; se não estiver, descartar.
- Quer o visual **igual ao nível da Apple, mas sem "cara de IA"**: sem neon, sem degradês genéricos.
- **Liquid Glass**: transparente, distorção forte nas bordas (lente), reflexo fino, gotas que
  **se fundem** quando se aproximam (metaballs). Botões de janela **pequenos e simples**.
- **Desempenho importa muito**: o PC de desenvolvimento tem Intel UHD 770 e 7,7 GB de RAM.
  Já houve reclamação de lentidão. Medir sempre (`--fps`) antes e depois.
- Antivírus do Windows apaga `elo.exe` após compilar: **ignorar**, usar `cargo run --release -q --`.
- Rejeitado: embutir o Chrome do Windows numa janela do Elo ("horrível, não é nativo"). Apps
  só serão nativos quando o Elo for o sistema de verdade (compositor próprio).
- Escolhas de identidade (proposta aprovada com "perfeito"): conceito "elo de corrente",
  logo de **dois anéis entrelaçados**, cor **verde-água #0F9D8A** + destaque coral, neutros
  quentes. Fonte desejada: **Inter** (falta autorização para baixar).

## 3. Hardware

| Máquina | Uso |
|---|---|
| PC Windows 11 Pro (Intel UHD 770, 7,7 GB, tela 1920×1080) | Desenvolvimento atual |
| **MacBook Pro 2019 (Intel + chip T2)** | Máquina de teste do Elo OS real, via **SSD externo NVMe USB 3.2/Thunderbolt** |

Boot no Mac: ⌘R → Utilitário de Segurança de Inicialização → "Sem Segurança" + "Permitir
mídia externa"; ligar segurando ⌥ e escolher "EFI Boot". Kernel base: **t2linux** (faz
teclado, trackpad, Wi-Fi — firmware copiado do macOS —, áudio e Touch Bar funcionarem;
suspensão ainda instável).

## 4. Estrutura do repositório

```
compiler/   linguagem Elo (Rust): lexer, parser, checker, interpretador, VM de bytecode
            lib + binário `elo`; testes em compiler/tests/
ui/         ELO UI (Rust): janela com Vello + wgpu, Liquid Glass, apps do sistema
  src/main.rs        app principal: janelas, dock, barra de menus, central de controle
  src/view.rs        componentes (Toggle, Slider, Button...), animações, Settings globais
  src/glass.wgsl     shader do Liquid Glass (fusão de gotas, lente, reflexo, tema escuro)
  src/compositor.rs  passada final na GPU
  src/config.rs      app Config (ajustes do sistema)
  src/app.rs         roda `view`s escritas em Elo dentro da ELO UI
  src/host.rs        experimento descartado: Chrome do Windows numa janela
  src/wallpaper.rs   papéis de parede vetoriais
  assets/wallpapers/ big-sur.png (Unsplash, licença livre — ver CREDITS.md)
examples/   programas Elo (tour, bench, vmtest, bedroom, bedroom_ui...)
spec/ELO.md referência completa da linguagem + roteiro
PLANO.md    plano original (bibliotecas, arquitetura, fases)
estudos/    (não versionado) código do Deepin clonado só para estudo — é GPL, não copiar
```

## 5. Como compilar em outro computador

### Windows
1. Rust: `winget install Rustlang.Rustup`, depois `rustup default stable-x86_64-pc-windows-gnu`
   (dispensa o Visual Studio).
2. Para a ELO UI (wgpu precisa do `dlltool`): `winget install BrechtSanders.WinLibs.POSIX.UCRT`
   e pôr `...\WinGet\Packages\BrechtSanders.WinLibs.POSIX.UCRT_*\mingw64\bin` no PATH.
   (O `dlltool` que vem com o Rust não basta: falta o assembler.)
3. Ou use o toolchain MSVC + Visual Studio Build Tools, se preferir.

### macOS / Linux
`curl https://sh.rustup.rs -sSf | sh` e pronto (no Linux: pacotes de Vulkan/Wayland/X11).

### Comandos
```
cd compiler
cargo run --release -q -- run ../examples/tour.elo --fast   # roda um programa
cargo run --release -q -- check ../examples/tour.elo        # checagem de tipos
cargo run --release -q -- run ../examples/bench.elo --engine # mostra o motor usado
cargo test --release                                         # testes da linguagem

cd ../ui
cargo run --release                                  # desktop ELO UI
cargo run --release -- --app ../examples/bedroom_ui.elo   # abre uma view escrita em Elo
cargo run --release -- --fps                         # mede quadros por segundo
cargo test --release                                 # testes do organizador de janelas
```
Variáveis úteis: `ELO_DUMP=1` (mostra o bytecode), `ELO_WALLPAPER=arquivo.jpg`.

## 6. Estado atual

### Linguagem Elo — v0.5 (detalhes em `spec/ELO.md`)
- Sintaxe por indentação, inglês, estilo Swift: `let/var`, `fn`, `struct` (métodos, valor
  padrão, semântica de valor), `enum` + `match` (faixas, exaustividade), listas, mapas,
  faixas `0..<n`/`1...n`, closures `{ x in }`/`$0`/closure no fim da chamada, `?.`/`??`,
  argumentos com nome, `+=` etc.
- Tempo e casa embutidos: `after 3 min`, `every 10 sec times 3`, `when temp > 28`.
- **Checador de tipos** gradual (`elo check`): lista todos os erros com dica; saída `--json`
  para IA. Aceita grafias do Swift (`Int`, `String`...).
- **VM de bytecode** com superinstruções (`ArithLC/GC/LL`): `fib(27)` 247 ms → 21 ms. Cobre a
  linguagem inteira; só função declarada dentro de função cai no interpretador.
  Os dois motores dão saída idêntica em todos os exemplos (conferido linha a linha).
- **Views** (`view`, `state`, `$binding`, `if/for` na árvore, ações de `Button`) rodando na
  ELO UI via `--app`. 6 testes em `compiler/tests/views.rs`.

### ELO UI
- Renderização na GPU (Vello + wgpu), fundo cacheado (0% CPU parado), 60 fps no Intel UHD 770.
- **Liquid Glass** (shader próprio): desfoque, lente na borda, aberração cromática, reflexo,
  translucidez/tema escuro configuráveis, **fusão de gotas** (smooth-min de SDFs) entre
  painéis próximos; botão do slider e seletor viram gota de vidro ao mover.
- Barra de menus (logo de anéis, menus, Wi-Fi/som/controle, relógio pt-BR), dock com ícones
  vetoriais e ampliação, Central de Controle que "pinga" da barra, UI Kit de componentes,
  botões de janela (ponto vermelho que revela amarelo/verde), minimizar = **bolha de sabão
  que estoura**, reabrir = bolha que vira janela.
- **App Config**: Appearance (tema, cor de destaque, translucidez, wallpaper), Dock (tamanho,
  ampliação), Display & Sound, Network, About. Salvo em `%APPDATA%\Elo\settings.txt`.
- **Janelas que se organizam**: nova janela abre ao lado; sem espaço, as abertas deslizam
  para a esquerda (5 testes).

### Ainda não existe
- O sistema operacional bootável (kernel, compositor Wayland, instalador).
- Ponte com Mac/Windows/celular, casa real, IA do sistema, app de arquivos.

## 7. Plano para continuar

### Fase A — Elo OS bootável (próxima grande etapa)
1. Ambiente Linux: WSL2 (`wsl --install -d Ubuntu` — o nome `Ubuntu-24.04` não existe no
   Windows do Caio) ou direto no Mac/Linux.
2. **Compositor Wayland em Rust com Smithay**, reaproveitando `ui/` (Vello, Liquid Glass,
   janelas, dock, barra). Primeiro rodando aninhado (janela dentro do Linux), depois como
   sessão principal (DRM/KMS).
3. Apps Linux nativos (Chrome, Firefox...) abrem como janelas do Elo — com vidro por cima e os
   botões de janela do Elo. Apps Windows via Wine/Proton; apps Mac só via Ponte.
4. Imagem bootável: base mínima (Debian/Arch) + kernel **t2linux** + compositor Elo como sessão
   + instalador próprio → **ISO** para pendrive/SSD. Testar no MacBook Pro 2019 por SSD externo.

### Fase B — Apps nativos: ArtCraft Crafting Apps
Os 12 apps de https://getartcraft.com/apps (GitHub: https://github.com/storytold), todos
**Rust, Apache-2.0**, nativos (sem Electron), com controle por CLI/JSON/**MCP** — encaixam
perfeitamente na IA do Elo:

| App | Função | Repositório |
|---|---|---|
| PhotoCraft | edição de imagem | storytold/photocraft |
| VectorCraft | ilustração vetorial | storytold/vectorcraft |
| FilmCraft | edição de vídeo | storytold/filmcraft |
| LightCraft | biblioteca de fotos + RAW | storytold/lightcraft |
| PdfCraft | PDF | storytold/pdfcraft |
| EffectCraft | motion graphics/VFX | storytold/effectcraft |
| DesignCraft | diagramação | storytold/designcraft |
| WordCraft | processador de texto | storytold/wordcraft |
| SoundCraft | áudio (DAW) | storytold/soundcraft |
| DeckCraft | apresentações | storytold/deckcraft |
| CADCraft | CAD | storytold/cadcraft |
| GridCraft | planilhas | storytold/gridcraft |

Plano: compilar do código-fonte para Linux, empacotar como apps do sistema, ícones na dock,
abrir nas janelas do Elo, registrar o canal MCP de cada app na IA do sistema. Licença
Apache-2.0: manter LICENSE/NOTICE e créditos ("by ArtCraft"); a licença **não** cede as marcas,
então manter os nomes originais com crédito ou fazer fork renomeado. Ainda **não instalar**
(pedido do Caio). Eles também rodam em WebAssembly — dá para testar antes do OS existir.

### Fase C — Linguagem
- Mais componentes/modificadores SwiftUI (`.padding()`, imagens, listas com rolagem, campo de
  texto), vários apps simultâneos (cada `view` uma janela), biblioteca `casa`.
- `async/await`, módulos/pacotes (`use casa`), efeitos/permissões declarados
  (`app "X" needs casa.luzes, net`), compilador nativo (Cranelift/LLVM), LSP para editores.

### Fase D — Conexão e IA
- **Ponte**: KDE Connect/GSConnect (celular), scrcpy, RustDesk/Sunshine (janelas remotas),
  WireGuard/iroh (rede privada), Syncthing (arquivos), libimobiledevice (iPhone).
- **Casa**: Home Assistant como referência, Matter, Zigbee2MQTT, tinytuya (LEDs Smart Life),
  Broadlink + SmartIR (ar por infravermelho), HomeKit (Siri), Alexa Smart Home Skill.
  Falta saber do Caio: marca do ar, app dos LEDs, se tem Alexa, iPhone ou Android.
- **IA**: llama.cpp + whisper.cpp + Piper (pt-BR) locais, Claude na nuvem, MCP para ferramentas,
  permissões por categoria, histórico auditável e desfazer.

### Outros apps do sistema planejados
Arquivos (organizado por tipo/origem, linha do tempo, busca em linguagem natural, todos os
dispositivos num lugar), Fotos, Casa (mapa da casa, cenas), Ponte, Assistente, Terminal, Loja.

## 8. Lições aprendidas

- **Medir antes de afirmar**: a VM etapa 2 regrediu ~50% sem aviso; só uma medição lado a lado
  com a versão anterior revelou. Superinstruções resolveram.
- 3× supersampling e vidro em botões pequenos derrubaram o FPS no Intel UHD; Vello já faz
  antialiasing analítico, 1× basta. Fundo deve ser cacheado.
- O PowerShell 5 corrompe acentos se usar `Get-Content/Set-Content` sem `-Encoding utf8`;
  `[IO.File]` resolve caminhos relativos a partir de outra pasta — usar caminhos absolutos.
- Capturas de tela de janelas DirectX podem vir velhas; para lógica, preferir testes automáticos.
