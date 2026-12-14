<p align="center">
  <img src="./assets/app-icon.png" width="96" height="96" alt="">
</p>

<h1 align="center">Geodata Editor</h1>

<p align="center">
  <strong>Editor 3D de geodata para Lineage II.</strong><br>
  Ajuste a altura e a passabilidade das células diretamente no mapa.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Plataforma-Windows-356FA3" alt="Plataforma: Windows">
  <img src="https://img.shields.io/badge/Linguagem-Rust-985431" alt="Linguagem: Rust">
  <img src="https://img.shields.io/badge/Interface-GPUI-80622C" alt="Interface: GPUI">
</p>

<p align="center">
  <a href="https://github.com/majestic-world/Geodata-Editor/releases/latest"><strong>Baixar para Windows</strong></a> ·
  <a href="#uso">Uso</a> ·
  <a href="#build">Build</a> ·
  <a href="#licença">Licença</a>
</p>

<br>

<p align="center">
  <img src="./assets/image.png" width="90%" alt="Mapa 22_22 Classic com texturas, uma célula selecionada e os controles de altura e passabilidade no Inspector">
</p>

## Uso

Abra `GeodataEditor.exe`, selecione a pasta do cliente, o mapa **Normal** ou **Classic** e a geodata (`.l2j`, `.l2g` ou `_conv.dat`). Clique em **Carregar projeto**.

Edite a célula no **Inspector**. `Ctrl+S` cria um backup `.bak` e salva no arquivo aberto.

O editor tenta iniciar o mapa com **DirectX 12**. Se a inicialização falhar, tenta as demais APIs disponíveis. Se o projeto carregar mas o mapa ficar vazio, clique na mensagem do rodapé para consultar a GPU, a API gráfica e o estado do quadro.

Para testar uma API específica sem troca automática, feche o editor e execute no PowerShell, na pasta do programa:

```powershell
$env:WGPU_BACKEND = "dx12"  # ou "vulkan"
.\GeodataEditor.exe
```

Para voltar à seleção automática, remova a variável com `Remove-Item Env:WGPU_BACKEND` antes de abrir o editor novamente.

## Build

Requisitos: [Rust](./rust-toolchain.toml) via rustup, Visual Studio Build Tools com C++/MSVC, Windows SDK com `fxc.exe` e Make.

```powershell
make build
```

Saída: `dist\GeodataEditor.exe`.

## Licença

[GPL-3.0-or-later](./LICENSE). Ao redistribuir o editor, inclua as licenças de [Inter](./resources/fonts/Inter-OFL.txt) e [JetBrains Mono](./resources/fonts/JetBrainsMono-OFL.txt) e ofereça acesso gratuito ao código-fonte correspondente.
