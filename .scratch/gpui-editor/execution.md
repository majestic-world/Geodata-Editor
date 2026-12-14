# Migração GPUI — execução

Fonte: [spec.md](spec.md). Checkout: C:/Workspace/geodata-editor. Branch: main.

base_sha: 38a4f516b4e286e138cf70c8081750539a02422b

Base: índice e arquivos rastreados sem mudanças; spec local preexistente, não rastreada. Não publicar nem alterar arquivos de cliente.

Interfaces confirmadas: comandos da sessão e efeitos observáveis no documento, testes existentes de arquivo e renderer, aplicação Windows real. Sem suíte de janela simulada.

| Ticket | Depende de | Estado |
| --- | --- | --- |
| [01 Provar composição do mapa no Windows](issues/01-viewport-real.md) | — | done |
| [02 Desacoplar uma edição completa da UI](issues/02-session.md) | 01 | done |
| [03 Exibir janela integrada com temas e controles](issues/03-window.md) | 02 | implemented |
| [04 Abrir e substituir uma região](issues/04-project.md) | 03 | done |
| [05 Navegar, filtrar e selecionar no mapa](issues/05-workspace.md) | 04 | implemented |
| [06 Editar células e salvar com segurança](issues/06-editing.md) | 05 | done |
| [07 Distribuir uma única interface GPUI](issues/07-release.md) | 06 | implemented |

## Decisões posteriores à spec

- Usuário confirmou interface gráfica somente no Windows e remoção completa de egui, preservando a portabilidade da biblioteca de geodata.
- Usuário autorizou a ponte Win32 de Raw Input com `unsafe` exclusivamente em crate separado, API segura e mesmo loop. A biblioteca principal continua com `forbid(unsafe_code)`.


## 01 — Prova de composição

`5b1f08e9a4d275166a6aca0241adaaa881d9aa85` — Windows x64, MSVC 14.51.36231, SDK 10.0.26100.0 (fxc), RTX 4070 Ti SUPER. GPUI e gpui_platform 0.3.0, wgpu 0.19.4. Rust 1.99 falhou em DropGuard; mínimo elevado a 1.100, validado em 1.100.1. Perfil e 22_22.l2j temporários. Release Classic 1085×820 100%, 30 quadros de aquecimento + 100 por percurso: mediana/p95 (µs) egui colisão 8336/8447, texturas 8319/8491; GPUI com Raw Input colisão 8331/8377, texturas 8335/8373. CPU ociosa em 1 s: 0,180 núcleo egui vs 0,015 GPUI na primeira prova. Mapa e 1370 lotes reais, clique repetido em (538,550) → (1054,1065,L0) após maximizar/restaurar, W, Home, roda, menu, diálogo sem vazamento e saída 0. Usuário validou captura física nas duas ordens, perda de foco, DPI fracionário, tooltip, menu, diálogo e minimizar/restaurar. 5 testes de câmera/viewport aprovados, 2 GPU ignorados para validação integrada. Próximo: isolar a sessão.

## 02 — session

`4829c227d00113878bb86d1c69142f05ab86838f` — TDD: EditorSession ausente → 23 testes passaram (sessão, seleção, viewport, câmera, três formatos, altura, histórico e backup). Save point distinto da base inclusive em ramificação e falha. Próximo: janela e controles GPUI.

## 03 — window

`2ce9da4452f4ce4d99dd29e4402ae7a8dee2b734` — Build release e inspeção do app com os dois temas, reinício no tema claro, SVGs embarcados, menu, ajuda, Escape, duplo clique nativo, maximizar/restaurar e encerrar. 2 testes de preferências e pacote. Arraste/Snap no artefato final. Próximo: abertura e troca.

## 04 — project

`52844cb32c7ee20751b3647004626a84db23271a` — TDD seletor e variante; 14 testes passaram, inclusive worker real Classic (408336 triângulos, 1370 lotes). Build release. App sem argumentos → histórico, cancelar no seletor, Normal, carregamento sem entrada, Ctrl+O → 98_97 ausente: erro junto ao campo sem trocar cena ou arquivo. Capturas locais: C:\Users\Dev\AppData\Local\Temp\omp-computer-15f473ee119691d0.png, C:\Users\Dev\AppData\Local\Temp\omp-computer-15f473fa221691d3.png, C:\Users\Dev\AppData\Local\Temp\omp-computer-15f474292e9691d9.png. Próximo: workspace e filtros.

## 05 — workspace

`7b021483a2a2fce95477fb1229ce8d37178c01ae` — 22 testes aprovados incluindo GPU, picking, filtros, chunks, seleção e ambas as ordens dos botões. Release: picking 1056,1069, troca de aba e alargamento do painel sem perder seleção, filtros, desligar texturas durante a tarefa, conclusão 1370 lotes sem religar a opção e reativação em cache. Próximo: edição e salvamento.

## 06 — editing

`525ebb560a5e6b7380fc77ceb697899cb47509c8` — 26 testes release verdes, incluindo regressão de reordenação de pisos. Em cópia isolada 22_22 Classic: picking e digitação 1050,1020, L1, máscara 0000, arraste −3528→−3480 mantendo a camada editada ao mudar de índice; Ctrl+Z/Y/S, resumo e .bak idêntico ao original, rolagem até restaurar bloco.

## 07 — release

`1b3986568b2b49d057a8ff7764a3fd33b74f1a0a` — GPUI único sem egui nem winit (cargo tree --locked). make build, --help, ícone e licenças OK; metadado PE herdado 0.1.0.0 diverge de 1.6.0 do Cargo. Release, mesmo percurso 1085×820 do ticket 01: colisão 8333/8683 µs, textura 8314/8584 µs, CPU ociosa 0,045 núcleo. cargo fmt e suite padrão: 82 verdes. Com GPU e cliente: 97 + 1 integração verdes; resolves_real_giran_material_alpha_semantics falha na ausência de export esperado em Giran_Village_T do Client 166 (src/unreal.rs:3370). Cópia real 26_16.l2g e 22_22_conv.dat sintético abertos, editados, gravados e reabertos no executável: NSWE 0000 nas células 953,907 e 1024,979; .bak idênticos. L2J e L2G originais conferidos por cmp. Cancelamento da alternativa 27_22_Classic mantém Normal. Sem segundo monitor e sem evidência individual de todas as escalas físicas.

## Revisão integrada (base 38a4f516b4e286e138cf70c8081750539a02422b)

## Standards

**Violações documentadas**

- **P2 — Cancela a navegação ao abrir a confirmação de variante** (`src/editor_view/gpui_viewport.rs:479–485`). `docs/design/README.md:55–58` exige que diálogos bloqueiem a entrada do mapa. Se `W` estiver pressionado durante a troca, a confirmação abre sem passar por `show`/`release`. A câmera continua andando e o diálogo ignora a soltura da tecla.
- **P2 — Preserva o resultado exibido no diálogo** (`src/editor_view/gpui_viewport/chrome.rs:455–459`). `README.md:47` promete acesso ao resultado completo. Ao salvar durante a preparação de texturas, o diálogo lê `ui.status` a cada renderização; a conclusão das texturas (`src/editor_view/loading.rs:313–325`) substitui o relatório de gravação, mesmo com o diálogo aberto. Capture a mensagem ao abri-lo.
- **P3 — Aplica a paleta documentada** (`src/editor_view/gpui_viewport.rs:458–465`; `src/editor_view/gpui_viewport/workspace.rs:331–336`). `docs/design/README.md:9–21,55–56` define cores por tema, inclusive para erros. Uma falha ao inicializar o viewport usa as cores escuras mesmo com tema claro salvo; o divisor redimensionável usa `0x777777` nos dois temas.

**Possíveis smells — julgamentos, não violações**

- **Duplicated Code / Feature Envy** — `gpui_viewport.rs:201–203` e `src/editor_view.rs:2148–2150` repetem `pending_plain_selection = false`, `rectangle_start = None` e `pending_line = None`. A sessão pode expor um único cancelamento.
- **Data Clumps** — `src/editor_view.rs:390–403` copia `visual_stride`, `show_nswe_icons` e os demais filtros para outro `EditorUi`. Um tipo de opções visuais separaria os dados do worker do estado de interação.
- **Repeated Switches** — `gpui_viewport/project.rs:22–25,56–72` repete `match kind` para escolher o caminho e seus metadados. Centralize o descritor do campo.
- **Speculative Generality** — `session.rs:111–128` recebe `EditorAction::OpenProject => return`, embora a abertura seja interceptada antes da sessão. Retire a variante dos comandos de documento.
- **Mysterious Name** — `session.rs:5–12`: `Number::Depth` altera `brush_height`, enquanto `Number::Height` altera a altura da célula. Nomeie os campos pelos respectivos alvos.

**Veredito: incorreto — confiança 0,96.** A confirmação pode deixar a câmera em movimento e o diálogo de resultado pode perder o relatório que deveria exibir. Revisão estática, sem executar testes.

## Spec

### (a) Requisitos parciais

- **P2 — Reponha Salvar e Refazer no menu.** “Menus, botões e atalhos disparam as mesmas ações” (`spec.md:83`). O menu GPUI omite essas duas ações, disponíveis no menu anterior e ainda presentes na barra (`src/editor_view/gpui_viewport/chrome.rs:421–432`).
- **Validação pendente.** “Validar […] troca de monitor e escalas 100%, 125%, 150% e 200%” (`spec.md:125`). O registro final declara que faltaram o segundo monitor e evidências individuais de todas as escalas (`execution.md:53`).

### (b) Ampliação de escopo

- **Restrição de toolchain.** “Verificar a versão mínima de Rust declarada (1.85)” (`spec.md:73`). O patch exige 1.100 também para compilar a biblioteca sem GPUI e fixa 1.100.1 para o checkout inteiro (`Cargo.toml:5`, `rust-toolchain.toml:2`). A incompatibilidade observada na prova está registrada em `execution.md:29`.

### (c) Implementações incorretas

- **P2 — Preserve os atalhos nos campos numéricos.** “Manter `Ctrl+O` […] `Ctrl+S` […] `Ctrl+Z` e `Ctrl+Y`” (`spec.md:102`). O campo focado interrompe a propagação antes de verificar se trata a tecla; os quatro atalhos não chegam ao dispatcher (`src/editor_view/gpui_viewport/numbers.rs:76–81`).
- **P2 — Permita desligar texturas durante a troca.** “Distinguir a tarefa de texturas da troca de projeto” (`spec.md:87`). Com texturas ligadas, a substituição as prepara dentro do worker de projeto, mas desabilita o botão até terminar (`src/editor_view/loading.rs:398–406`, `src/editor_view/gpui_viewport/chrome.rs:153–157`).
- **P2 — Associe falhas do cliente ao campo correto.** “Receber erros junto ao campo incorreto” (`spec.md:22`). Um cliente sem o pacote `.unr` esperado faz o formulário destacar o arquivo de geodata válido (`src/editor_view/loading.rs:309–312`, `:359–365`).
- **P2 — Consuma o movimento pendente antes de mudar os botões.** “Arraste direito gira. Dois botões elevam ou descem” (`spec.md:102`). Entre quadros, soltar o direito descarta deltas acumulados; soltar o esquerdo faz deltas de elevação virarem rotação (`src/editor_view/gpui_viewport.rs:354–361`, `:489–491`).
- **P2 — Preserve o resultado exibido do salvamento.** “Expor mensagens completas, inclusive falhas e resumo da gravação” (`spec.md:98`). Se o worker de texturas terminar com o diálogo de salvamento aberto, ele sobrescreve a mensagem que o diálogo exibe (`src/editor_view/loading.rs:313–324`, `src/editor_view/gpui_viewport/chrome.rs:457`).

**Veredito: incorreto.** Há regressões reproduzíveis pelos fluxos acima. **Confiança:** alta; revisão estática, sem executar testes.

### Disposição

- Standards: corrigidos liberação de entrada e relatório estável, paleta, gesto centralizado, filtros tipados, descritor de caminhos, escopo dos comandos e nomes de campos.
- Spec: corrigidos menu, atalhos, desligamento das texturas na substituição, foco da confirmação, mensagens específicas por campo, ordem dos deltas e relatório estável. O piso de Rust fica documentado e mantido: a interface é parte do pacote padrão e o GPUI falhou com 1.99 durante a prova. Não prometer suporte do pacote em toolchains não validadas. Isso não introduz dependência de GPUI na biblioteca em outros sistemas. Não houve publicação.
- Validações externas pendentes: segundo monitor ausente; escala física fracionária confirmada na prova pelo usuário, sem percentual especificado. Não há evidência de todas as escalas físicas nem de Snap. O teste de Giran precisa de um cliente com os exports exatos. O recurso PE pré-existente usa 0.1.0.0 e não acompanha o 1.6.0 do Cargo e da UI; não foi alterado pela migração.
- Evidências locais: [abertura](evidencias/abertura.png), [carregamento](evidencias/carregamento.png), [erro](evidencias/erro.png), [mapa](evidencias/mapa.png), [tema claro](evidencias/claro.png), [escuro e grade](evidencias/escuro.png), [duas camadas](evidencias/multilayer.png). A oferta 11_21 Normal foi aceita no executável e carregou nove pacotes de contexto.

### Correções e validação final

- `26371ae7f74b744c91675bc82fc88197f0ce4834` — 98 testes de biblioteca com GPU, worker e 1 integração; reabertura 22_22 (1149,1121) NSWE 0000 após gravar, backup exato, atalhos a partir dos campos, carregamento com texturas desligadas durante a troca, relatório preservado após a conclusão de 1370 lotes, alternativa 27_22_Classic aceita, pacote 98_97 ausente destacado na pasta do cliente.
- `98d80524bbfdca40f578da11d258c1a69ae340c8` — Segunda leitura de Standards: distinguir paleta ativa da persistida nos erros de desenho, usar a cor de divisor. Segunda leitura de Spec: não deixar altura pendente criar uma ramificação ao solicitar refazer. Verificação final: make build, --help, cargo fmt (editor e ponte), árvore Cargo sem egui/winit e cargo test --release --locked --offline (83 aprovados). Execução com casos ignorados e recursos reais, exceto o de Giran citado: 98 de biblioteca e 1 de integração aprovados. Teste manual na distribuição: depois de desfazer NSWE, digitar 8 na altura sem confirmar e acionar Ctrl+Y, retornou a máscara 1111 sem alterar −1376. Ambos os temas e o divisor conferidos. Não induzida falha fatal de GPU.

Tickets 03, 05 e 07 permanecem implementados, sem encerramento integral dos critérios de desktop.
