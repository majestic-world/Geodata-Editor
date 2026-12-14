<p align="center">
  <img src="./assets/app-icon.png" width="96" height="96" alt="">
</p>

<h1 align="center">Geodata Editor</h1>

<p align="center">
  <strong>Editor 3D de geodata para Lineage II.</strong><br>
  Selecione células no mapa do cliente e ajuste a altura e as direções de passagem de cada camada.
</p>

<p align="center">
  <img src="https://img.shields.io/badge/Plataforma-Windows-356FA3" alt="Plataforma: Windows">
  <img src="https://img.shields.io/badge/Linguagem-Rust-985431" alt="Linguagem: Rust">
  <img src="https://img.shields.io/badge/Interface-GPUI-80622C" alt="Interface: GPUI">
</p>

<p align="center">
  <a href="https://github.com/majestic-world/Geodata-Editor/releases/latest"><strong>Baixar para Windows</strong></a> ·
  <a href="#documentação">Documentação</a> ·
  <a href="#build">Build</a> ·
  <a href="#licença">Licença</a>
</p>

<br>

<p align="center">
  <img src="./assets/image.png" width="90%" alt="Mapa 22_22 Classic com texturas, uma célula selecionada e os controles de altura e passabilidade no Inspector">
</p>

## Documentação

Abra `GeodataEditor.exe`, selecione a pasta do cliente que contém `Maps` e escolha a geodata (`.l2j`, `.l2g` ou `_conv.dat`). Confira o pacote antes de clicar em **Carregar projeto**: para a região `22_22`, **Normal** usa `22_22.unr` e **Classic** usa `22_22_Classic.unr`.

- **Navegar:** `WASD` move a câmera, `Q` e `E` descem e sobem, `Shift` acelera e `Home` restaura a vista. Arraste com o botão direito para girar, com os dois botões para mudar de altura ou use a roda para aproximar e afastar.
- **Selecionar:** clique para aplicar o pincel ou informe **Geo X** e **Geo Y** no **Inspector**. Com `Shift`, clique para alternar uma célula ou arraste para selecionar um retângulo. Com `Ctrl`, marque os extremos de uma faixa. `Esc` limpa a seleção.
- **Editar:** escolha a camada no **Inspector** antes de ajustar a altura ou a passabilidade **NSWE**. Na bússola, setas indicam passagens abertas e traços indicam bloqueios. Clique em uma combinação para aplicá-la à seleção.
- **Salvar:** `Ctrl+Z` desfaz, `Ctrl+Y` refaz e `Ctrl+S` salva no arquivo aberto, após criar uma cópia `.bak`. O cabeçalho indica alterações não salvas. O rodapé compara os blocos com a base de restauração, mesmo após salvar.
- **Trocar de região:** `Ctrl+O` abre **Projeto**. Mudar os caminhos no formulário não altera o destino da gravação. O mapa atual continua visível, com a edição bloqueada, até a troca terminar.

**Texturas** carrega os materiais sob demanda. Em **Visualização → Desempenho**, ajuste o limite de FPS do mapa, a suavização de bordas (MSAA) e o cache. Os padrões são 60 FPS, MSAA 4× quando disponível e 512 MiB. O limite de cache só vale com as texturas desligadas: se a cena não couber, o editor a libera e recarrega na próxima ativação.

**Atualizações:** ao iniciar, o editor consulta as versões publicadas no GitHub. Com sua confirmação, verifica o tamanho e o SHA-256 do download, guarda a versão anterior em `GeodataEditor.exe.old` e reinicia. Se a consulta ou o download falhar, a versão atual abre normalmente.

## Build

No Windows, instale o Rust via rustup ([versão do projeto](./rust-toolchain.toml)), Visual Studio Build Tools com C++/MSVC, Windows SDK com `fxc.exe` e Make.

```powershell
make build
```

O [Makefile](./Makefile) gera `dist\GeodataEditor.exe` e copia as licenças para `dist\`. Para abrir uma região diretamente, ajuste os caminhos do cliente e da geodata:

```powershell
.\dist\GeodataEditor.exe --input "C:\geodata\22_22.l2j" --client-root "C:\Cliente" --type classic
```

Use `cargo run --release` para executar sem empacotar e `make tests` para rodar os testes. Consulte as [notas sobre a interface e a renderização 3D](./docs/design/README.md) para entender como GPUI e wgpu compartilham a janela.

<details>
<summary>Testar o carregamento com um cliente local e uma GPU</summary>

Use uma geodata que corresponda a uma região do cliente. O teste verifica a geometria de colisão, as células e as texturas sem salvar o arquivo.

```powershell
$env:GEODATA_EDITOR_CLIENT = "C:\Cliente"
$env:GEODATA_EDITOR_L2J = "C:\geodata\22_22.l2j"
cargo test --release real_worker_prepares_matching_document_collision_overlays_and_textures -- --ignored --nocapture
```

</details>

## Licença

[GNU GPL v3 ou posterior](./LICENSE) (`GPL-3.0-or-later`). Ao distribuir o executável, forneça também o código-fonte correspondente sob a mesma licença ou indique onde obtê-lo gratuitamente.

O executável incorpora [Inter](./resources/fonts/Inter-OFL.txt) e [JetBrains Mono](./resources/fonts/JetBrainsMono-OFL.txt). Inclua os dois arquivos `*-OFL.txt` na distribuição.
