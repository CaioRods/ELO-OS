# Projeto Elo — Plano inicial

Sistema operacional focado em **conexão** (computadores, celulares, casa inteligente), com IA nativa,
linguagem própria (**Elo**) e interface própria (**ELO UI**) no padrão de acabamento da Apple.

> Regra de ouro: **aprender** com código aberto, **não copiar** código de licença incompatível
> nem recursos visuais da Apple (ícones, fontes SF, wallpapers). Identidade visual é nossa.

---

## 1. Arquitetura (resumo)

```
┌─────────────────────────────────────────────────────────────┐
│ Apps Elo: Arquivos · Fotos · Estúdio (vídeo) · Pixel (edição) │
│           Casa · Ponte · Terminal · Ajustes                   │
├─────────────────────────────────────────────────────────────┤
│ ELO UI (declarativo, compilado, renderizado na GPU)          │
│ Assistente IA (agente com permissões + log + desfazer)       │
├─────────────────────────────────────────────────────────────┤
│ Serviços: Ponte (PC/Mac/celular) · Casa (IoT) · Mídia · Sync │
│ Compatibilidade: apps Windows (Wine) · apps Mac (via Ponte)  │
├─────────────────────────────────────────────────────────────┤
│ Compositor gráfico (wgpu/Vulkan) · Áudio · Rede · Arquivos   │
├─────────────────────────────────────────────────────────────┤
│ Kernel em Rust (+ Assembly no boot) — micro-kernel           │
│ Fase inicial: rodar sobre kernel Linux para ter drivers      │
└─────────────────────────────────────────────────────────────┘
```

Estratégia em duas trilhas:
- **Trilha A (rápida, resultado em semanas):** Elo + ELO UI + apps + Ponte + Casa rodando
  **sobre Linux** (como o ChromeOS/Android fazem). Já é um OS usável.
- **Trilha B (longa):** kernel próprio em Rust que, aos poucos, substitui o Linux.

---

## 2. Sistemas open source para estudar

| Projeto | O que aprender | Licença |
|---|---|---|
| **XNU / Darwin** (github.com/apple-oss-distributions) | Kernel real do macOS: Mach + BSD, IPC, launchd | APSL 2.0 |
| **opensource.apple.com** | Código aberto de cada versão do macOS (libc, dyld, CoreFoundation-lite) | APSL / várias |
| **swift-corelibs-foundation** | Como a Apple estrutura Foundation | Apache 2.0 |
| **PureDarwin** | Darwin bootável sem partes fechadas | APSL |
| **Darling** | Rodar binários macOS no Linux (compat. Mac) | GPL 3 |
| **ravynOS** | OS no estilo macOS sobre FreeBSD | BSD |
| **helloSystem** | Desktop com filosofia Mac (barra de menus global) | BSD |
| **GNUstep** | Reimplementação aberta do Cocoa/AppKit | LGPL |
| **SerenityOS** | OS inteiro do zero (kernel, UI, browser) — melhor referência didática | BSD 2 |
| **Redox OS** | Micro-kernel e userland **em Rust** | MIT |
| **Haiku** | Desktop rápido e coerente, herdeiro do BeOS | MIT |
| **ReactOS** | Reimplementação do Windows (compat. Windows) | GPL |
| **Asahi Linux** | Drivers para Macs Apple Silicon (GPU, etc.) | GPL / MIT |
| **Fuchsia (Zircon)** | Micro-kernel moderno do Google, capacidades | BSD / MIT |
| **seL4** | Micro-kernel com segurança provada matematicamente | GPL / BSD |
| **Theseus OS** | Kernel Rust experimental | MIT |
| **blog_os (phil-opp)** | Tutorial "escreva um OS em Rust" — ponto de partida | MIT / Apache |

## 3. Bibliotecas por área

### 3.1 Kernel e boot (Trilha B)
- **Limine** — bootloader moderno (UEFI/BIOS)
- **x86_64**, **aarch64-cpu**, **uefi-rs** — crates Rust para hardware
- **smoltcp** — pilha TCP/IP em Rust, sem alocação
- **talc / linked_list_allocator** — alocadores de memória do kernel
- **QEMU** — emulação para testar sem hardware real

### 3.2 Linguagem Elo (compilador)
- **LLVM** (via **inkwell**) — otimização máxima no build final
- **Cranelift** — compilação rápida para modo desenvolvimento
- **QBE** — backend minúsculo (alternativa ultra-leve ao LLVM)
- **tree-sitter** — gramática para realce de sintaxe e ferramentas da IA
- **logos** (lexer) + **chumsky** (parser) — escrever o front-end em Rust
- **salsa** — compilação incremental (base do rust-analyzer)
- **tower-lsp** — servidor de linguagem (autocompletar no VS Code)
- **ariadne / miette** — mensagens de erro bonitas (+ saída JSON para IA)
- Estudar: **Zig**, **Swift**, **Rust**, **Odin**, **Gleam**, **Roc**, **Vale**, **Mojo**

### 3.3 ELO UI (interface)
- **wgpu** — GPU portátil (Vulkan / Metal / DX12)
- **Vello** — renderização 2D vetorial na GPU (curvas, blur, gradientes)
- **Skia** (skia-safe) — alternativa madura de 2D
- **Taffy** — layout Flexbox/Grid (base para VStack/HStack)
- **Parley + Swash + cosmic-text** — texto, fontes e emojis de alta qualidade
- **AccessKit** — acessibilidade
- **winit** (dev) / **Smithay** (compositor Wayland próprio no OS)
- Estudar arquitetura: **SwiftUI**, **Svelte** (reatividade compilada), **Slint**,
  **Xilem**, **Iced**, **Dioxus**, **Makepad**
- Fontes abertas: **Inter**, **Geist** — ícones: **Lucide**, **Phosphor** (base para os nossos)

### 3.4 Conexão — "Ponte"
- **KDE Connect / GSConnect** — protocolo celular ↔ PC (notificações, arquivos, SMS)
- **scrcpy** — espelhar e controlar Android
- **RustDesk** — controle remoto em Rust (base para janelas remotas)
- **Sunshine + Moonlight** — streaming de janela/tela de baixa latência
- **WireGuard / Tailscale (headscale)** — rede privada entre dispositivos
- **iroh** — conexões P2P em Rust com NAT traversal
- **Syncthing** — sincronização de arquivos
- **mDNS (mdns-sd)** — descoberta automática na rede
- **libimobiledevice** — falar com iPhone pelo cabo/rede
- **OpenDrop / OWL** — implementação aberta de AirDrop
- **UxPlay** — receptor AirPlay

### 3.5 Casa inteligente — "Casa"
- **Home Assistant** — referência e integração com 2.000+ marcas
- **matter-rs (rs-matter)** e **connectedhomeip** — protocolo Matter
- **Zigbee2MQTT** + **Mosquitto (MQTT)** — sensores e lâmpadas Zigbee
- **tinytuya / localtuya** — LEDs e tomadas Tuya / Smart Life (local, sem nuvem)
- **python-broadlink** — infravermelho para ar-condicionado comum
- **SmartIR** — base de códigos IR de ar-condicionados
- **ESPHome, WLED, Tasmota** — firmware para LEDs e ESP32
- **HomeKit (HAP-python / hap-rs)** — aparecer na Casa da Apple / Siri
- **Alexa Smart Home Skill API** — integração oficial com Alexa
- **LG ThinQ, SmartThings, Midea (midea-local)** — ares com Wi-Fi

### 3.6 IA nativa
- **llama.cpp** — modelos locais rápidos (CPU/GPU)
- **whisper.cpp** — reconhecimento de voz local
- **Piper** — voz sintetizada local (inclui pt-BR)
- **openWakeWord** — "palavra de ativação" ("Ei Elo")
- **Model Context Protocol (MCP)** — padrão para a IA chamar ferramentas do sistema
- **Claude API** — modelo na nuvem para tarefas complexas
- **sqlite-vec / LanceDB** — memória e busca semântica de arquivos

### 3.7 Compatibilidade de apps
- **Wine / Proton / DXVK / VKD3D** — apps e jogos Windows
- **Box64 / FEX-Emu** — apps x86 em processadores ARM
- **Darling** — apps simples de linha de comando do Mac
- Apps Mac com interface → rodam no Mac real e aparecem via **Ponte**

### 3.8 Mídia (base dos apps próprios)
- **FFmpeg** — decodificar/codificar qualquer vídeo e áudio
- **GStreamer** — pipelines de mídia em tempo real
- **mpv / libmpv** — player de alta qualidade
- **MLT** — motor de edição de vídeo (usado pelo Kdenlive/Shotcut)
- **OpenTimelineIO** — formato de linha do tempo (Pixar)
- **libvips** — processamento de imagem muito rápido e leve
- **image-rs**, **rawler / LibRaw** — formatos e fotos RAW
- **GEGL / Babl** — edição não destrutiva (motor do GIMP)
- **OpenColorIO, lcms2** — gerenciamento de cor
- **PipeWire** — áudio e vídeo do sistema
- **ONNX Runtime** — IA de imagem (remover fundo, ampliar, recortar)
- Estudar: **Kdenlive, Shotcut, Olive, GIMP, Krita, Darktable, Graphite, Pinta**

---

## 4. Apps próprios

### Arquivos (explorador diferente, cara da Apple)
- **Sem "pastas" como centro:** tudo organizado por *o que é* e *de onde veio*
  (Fotos, Documentos, Projetos, Do iPhone, Do PC do trabalho).
- **Linha do tempo:** deslizar para o passado e ver os arquivos de qualquer dia.
- **Busca por linguagem natural:** "o PDF que o João mandou semana passada".
- **Visualização rápida** (barra de espaço) para tudo: vídeo, PSD, RAW, código.
- **Todos os dispositivos num lugar só:** Mac, Windows e celular aparecem como locais.
- **Pilhas inteligentes** e etiquetas automáticas feitas pela IA.
- **Coluna de detalhes** com preview grande, metadados e ações rápidas.

### Fotos
- Biblioteca única de todos os dispositivos, busca por rosto/objeto/lugar (IA local),
  memórias automáticas, RAW.

### Pixel (edição de imagem)
- Edição **não destrutiva** com camadas e ajustes, remover fundo e objetos com IA,
  redimensionar com IA, recorte inteligente, exportação para redes sociais.
- Motor: libvips + GEGL + wgpu (filtros na GPU).

### Estúdio (vídeo)
- Linha do tempo magnética, cortes por voz/IA ("tire as pausas"), legendas automáticas
  (whisper), correção de cor, exportação acelerada pela GPU.
- Motor: FFmpeg + MLT/OpenTimelineIO + wgpu.

### Também
- **Casa** (mapa da casa, cenas, rotinas), **Ponte** (dispositivos conectados),
  **Assistente**, **Terminal**, **Ajustes**, **Loja** (apps Elo + Windows).

---

## 5. Fases e entregas

| Fase | Duração estimada | Entrega |
|---|---|---|
| **0. Fundação** | 2 semanas | Repositório, spec Elo v0.1, estudo do blog_os e SerenityOS |
| **1. Linguagem** | 1–2 meses | Compilador Elo (Rust + Cranelift): variáveis, funções, `after`, `when` |
| **2. ELO UI** | 2 meses | Janela no Windows com VStack, Text, Button, Slider, Glass, animações |
| **3. Casa + IA** | 1 mês | Controlar LED e ar reais por comando de voz/texto |
| **4. Ponte** | 2 meses | Arquivos, notificações e área de transferência entre PC, Mac e celular |
| **5. Apps** | 3–6 meses | Arquivos, Fotos, Pixel, Estúdio (versões iniciais) |
| **6. Elo OS sobre Linux** | 2 meses | ISO bootável: compositor próprio + apps + Wine |
| **7. Kernel próprio** | contínuo | Kernel Rust em QEMU → hardware real |

## 6. Primeiros passos (esta semana)
1. Instalar **Rust**, **LLVM**, **QEMU**, **Git**.
2. Criar o repositório `elo` com a estrutura:
   ```
   elo/
     spec/        especificação da linguagem
     compiler/    compilador (Rust)
     ui/          ELO UI (wgpu + Vello + Taffy)
     casa/        integrações IoT
     ponte/       conexão entre dispositivos
     apps/        Arquivos, Fotos, Pixel, Estúdio
     kernel/      kernel Rust (Trilha B)
   ```
3. Escrever a spec v0.1 e o primeiro "Olá, mundo" em Elo.
4. Listar os aparelhos da casa (marca do ar, app dos LEDs, Alexa, iPhone/Android).

## 7. Hardware de teste

- **MacBook Pro 2019 (Intel + chip T2)** via SSD externo NVMe (USB 3.2/Thunderbolt).
  Liberar boot externo no Utilitário de Segurança de Inicialização (⌘R), bootar com ⌥.
  Base do kernel: projeto **t2linux** (teclado, trackpad, Wi-Fi, áudio e Touch Bar do T2).
- PC Windows atual (Intel UHD 770, 7,7 GB): desenvolvimento e WSL2.

## 8. Decisões pendentes
- Palavras-chave em inglês ou português?
- Nome final do OS (Elo OS?).
- Trilha A primeiro (recomendado) ou direto para o kernel?
