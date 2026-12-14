# Geodata Editor

Editor nativo para arquivos de geodata Lineage II (`.l2j`, `.l2g` e
`_conv.dat`).

## Distribuição Windows

A interface gráfica usa GPUI no Windows e o viewport 3D usa wgpu. Para compilar,
instale Rust via rustup (o projeto fixa a versão em `rust-toolchain.toml`),
Visual Studio Build Tools com C++/MSVC, Windows SDK com `fxc.exe` e Make.
A biblioteca de leitura e edição de geodata não requer a janela do Windows.

```powershell
make build
```

O executável público será criado em `dist\GeodataEditor.exe`. O perfil de
release usa LTO e remove símbolos de depuração antes da cópia.

Para executar pelo Cargo, use `cargo run --release`. O alvo Cargo se chama
`geodata-editor` e gera `target\release\geodata-editor.exe`; o `make build`
empacota esse binário como `dist\GeodataEditor.exe`, preservando o nome público
usado pelas releases e pela atualização automática.

## Uso

Sem argumentos, escolha a pasta do cliente, o tipo de mapa (Normal ou Classic)
e a geodata em **Abrir projeto**. Confira o pacote proposto antes de carregar.
O editor recupera os últimos caminhos e o tema. Para abrir uma região diretamente:

```powershell
.\dist\GeodataEditor.exe --input "C:\geodata\22_22.l2j" --client-root "C:\Cliente" --type classic
```

- **Inspector:** clique no mapa ou preencha Geo X/Y. Selecione a camada antes
  de ajustar altura ou passabilidade. Setas na bússola indicam passagem aberta;
  traços indicam bloqueio. Clicar em um preset aplica a máscara à seleção.
- **Visualização:** ajuste contexto, detalhe e filtros sem alterar o arquivo.
- **Projeto** (`Ctrl+O`): escolha outra região. Alterar um caminho no formulário
  não muda o destino da gravação.
- **Câmera:** `WASD` move, `Q/E` desce/sobe, `Shift` acelera, botão direito
  gira, os dois botões juntos movem na vertical, roda aproxima e `Home` restaura.
- **Seleção:** clique aplica o pincel; `Shift` alterna uma célula ou seleciona
  um retângulo ao arrastar; `Ctrl` com dois extremos segue uma faixa. `Esc` limpa.
- **Histórico:** `Ctrl+Z` desfaz, `Ctrl+Y` refaz. `Ctrl+S` salva no arquivo
  aberto e cria um backup `.bak`. O indicador no cabeçalho sinaliza alterações
  não salvas. A contagem no rodapé compara com a base de restauração original,
  mesmo depois de salvar. Clique na mensagem para ler o resultado completo.

## Atualização automática

Ao iniciar, o editor consulta a última release publicada no GitHub. Uma versão
mais nova precisa disponibilizar o asset `GeodataEditor.exe`. Quando encontrada,
uma janela nativa pergunta se a atualização deve ser instalada. O asset precisa
ter o digest SHA-256 publicado pela API do GitHub; o download é descartado se
o tamanho ou o digest não coincidirem.

Depois da confirmação, o editor baixa o asset, encerra, renomeia a versão em
uso para `GeodataEditor.exe.old`, ativa o novo executável e o reinicia. Falhas
de rede, API ou download não mostram erro e o editor abre normalmente.

## Licença

Este projeto é licenciado sob a **GNU General Public License, versão 3 ou
posterior** (`GPL-3.0-or-later`). O texto integral está em
[`LICENSE`](LICENSE).

Ao distribuir `GeodataEditor.exe`, distribua também o código-fonte
correspondente sob a mesma licença ou indique, junto do executável, onde ele
pode ser obtido sem custo.

Inter e JetBrains Mono são incorporadas ao executável. Inclua as licenças
`*-OFL.txt` copiadas por `make build` ao distribuir o pacote.

## Desenvolvimento

```powershell
make build
make tests
```

O carregamento do projeto e das texturas ocorre em segundo plano. A cena atual
permanece visível até a substituição estar pronta; a edição fica bloqueada durante
a troca de projeto. A primeira ativação de **Texturas** prepara os materiais.
Os uploads usam lotes de 16 MiB de memória temporária. O editor descarta do
desenho lotes texturizados e grupos de blocos e ícones NSWE fora da câmera.

Em **Visualização → Desempenho**, as preferências são salvas no perfil local:

- **Limite do mapa**: 30, 60 (padrão), 120 FPS ou Nativo (sincronizado com a
  tela). O limite vale para a navegação 3D, não para os controles nem para
  edições. O mapa parado não é redesenhado a cada interação com a interface.
  Minimizar suspende o desenho; perder o foco interrompe a navegação.
- **MSAA**: desligado, 2× ou 4× (padrão quando suportado). Só aparecem as
  opções compatíveis com a GPU. Aguarde o carregamento terminar para trocar.
- **Cache com texturas desligadas**: sem cache, 256, 512 (padrão) ou 1024 MiB.
  Ao desligar as texturas, o editor mantém a cena inteira se couber; caso
  contrário, libera a cena e recarrega na próxima ativação. O tamanho mostrado
  estima os dados da cena texturizada, não a VRAM total do processo. O limite
  não reduz a qualidade nem restringe a memória da cena ativa.

Para uso normal, execute `dist/GeodataEditor.exe`, gerado por `make build`.
O executável de `target/debug` prioriza depuração e pode ser bem mais lento.

Materiais opacos ignoram o alpha usado para especularidade. Materiais mascarados
respeitam o `AlphaRef` do cliente; opacidade separada e modos de composição são
preservados, com superfícies transparentes ordenadas de trás para frente.
A cena visual inclui BSP não sólido, sem incluir superfícies invisíveis ou
portais de zona/céu; os filtros da geometria de colisão permanecem independentes.

O contador de blocos alterados é incremental. Os overlays são atualizados em
chunks de 16×16 blocos, com buffers reutilizados; ícones NSWE ocultos só são
atualizados quando voltam a ficar visíveis.

Para verificar o carregamento completo com um cliente local e uma GPU:

```powershell
$env:GEODATA_EDITOR_CLIENT = "C:\caminho\cliente"
$env:GEODATA_EDITOR_L2J = "C:\caminho\22_22.l2j"
cargo test --release real_worker_prepares_matching_document_collision_overlays_and_textures -- --ignored --nocapture
```

Esse teste lê a geodata sem salvá-la, mas atualiza o histórico do editor.
Defina `APPDATA` para uma pasta temporária se quiser isolar esse histórico.
