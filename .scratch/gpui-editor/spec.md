# Geodata Editor — interface GPUI e redesign do workspace

Status: ready-for-agent

## Problem Statement

Quem edita geodata de Lineage II precisa enxergar a região, identificar a camada sob o cursor e alterar passabilidade ou altura sem perder a referência espacial. Hoje a abertura divide espaço com ferramentas de edição inativas. Durante o trabalho, várias barras e uma lista longa de controles competem com o mapa. O usuário quer substituir a interface egui por GPUI e alcançar o acabamento visual das referências Phoenix IDE e Patch Builder, sem perder precisão, desempenho nem segurança ao salvar.

## Solution

Entregar uma aplicação desktop em português do Brasil com duas experiências: uma abertura dedicada a configurar o projeto e um workspace centrado no mapa. A janela, os painéis, as ações e os estados de interação passam para GPUI. O mapa continua desenhado pelo renderer wgpu existente. A interface usa superfícies grafite, detalhes dourados discretos, iconografia vetorial e tipografia consistente, com tema claro equivalente. O usuário continua editando os mesmos arquivos, com os mesmos gestos, atalhos e regras de domínio. Não há conversão de projetos nem migração manual de preferências.

## User Stories

### Abrir e trocar de projeto

1. Como editor de geodata, quero iniciar em uma tela de abertura sem ferramentas inativas, para identificar imediatamente como carregar uma região.
2. Como usuário recorrente, quero recuperar o último cliente, a geodata, o tipo de mapa e o tema, para retomar o trabalho sem reconfiguração.
3. Como editor, quero escolher a pasta do cliente e a geodata em diálogos nativos e poder cancelá-los, para corrigir um campo sem perder os demais.
4. Como editor, quero abrir `.l2j`, `.l2g` e `_conv.dat` e consultar caminhos longos completos, para distinguir arquivos de mesmo nome em pastas diferentes.
5. Como editor, quero alternar entre Normal e Classic e ver o pacote `.unr` esperado, para conferir a correspondência entre região e cliente antes de carregar.
6. Como editor, quero receber erros junto ao campo incorreto, para corrigir dados ausentes, nomes inválidos ou caminhos inacessíveis sem reiniciar.
7. Como editor, quero aceitar ou recusar a variante disponível quando a solicitada não existe, para não carregar silenciosamente o mapa errado.
8. Como editor, quero saber quando nenhuma variante existe, para escolher outro cliente sem perder o projeto ativo.
9. Como usuário de automação, quero iniciar o editor com os argumentos atuais, para abrir diretamente uma região válida sem passar pelo formulário.
10. Como editor, quero ver o progresso do carregamento e continuar vendo a cena anterior durante uma troca, para saber que a aplicação está respondendo.
11. Como editor, quero que a edição e o salvamento fiquem indisponíveis durante a substituição do projeto, para não alterar o documento errado.
12. Como editor, quero que uma troca malsucedida preserve meu documento, minha cena e meu histórico, para continuar editando após corrigir o problema.

### Organizar o workspace

13. Como editor, quero ver o arquivo ativo, seu estado de alteração e as ações frequentes em uma barra compacta, para reservar mais altura ao mapa.
14. Como usuário do Windows, quero arrastar, maximizar por duplo clique, encaixar, minimizar, restaurar e fechar a janela normalmente, para manter meu fluxo de trabalho no desktop.
15. Como editor, quero acessar Projeto, Edição, Visualização e Ajuda, para encontrar comandos e consultar os controles da câmera e da seleção.
16. Como editor, quero alternar entre Inspector, Visualização e Projeto sem mudar a seleção, para ajustar o mapa sem perder a célula em edição.
17. Como editor, quero redimensionar o painel lateral, rolar seu conteúdo e recolher seções, para trabalhar em janelas de tamanhos diferentes.
18. Como editor, quero acompanhar região, coordenadas, camada, bloco, seleção, alterações e câmera na barra de status, para manter a referência durante a navegação.
19. Como editor, quero consultar a mensagem completa de uma operação, mesmo quando truncada, para entender falhas e conferir o resultado do salvamento.
20. Como usuário, quero alternar entre temas escuro e claro, para manter legibilidade sem mudar o significado das cores da cena.
21. Como usuário de teclado, quero distinguir foco, seleção e indisponibilidade nos controles, para operar a interface sem disparar comandos no mapa por acidente.

### Navegar e visualizar

22. Como editor, quero mover, elevar, girar, aproximar e restaurar a câmera com os controles conhecidos, para navegar com a mesma precisão da versão anterior.
23. Como editor, quero usar os dois botões do mouse para navegar verticalmente sem selecionar, para reposicionar a câmera sem afetar meu trabalho.
24. Como editor, quero que a célula atingida corresponda ao ponto visível sob o cursor após redimensionar ou trocar de monitor, para editar a superfície correta.
25. Como editor, quero alternar wireframe, culling, direções NSWE e texturas, para comparar a cena do cliente com a geodata.
26. Como editor, quero poder desativar texturas enquanto elas carregam e reutilizá-las depois, para controlar a visualização sem esperar uma segunda preparação.
27. Como editor, quero ocultar toda a geodata ou apenas as áreas totalmente livres, para isolar a geometria e as restrições de passagem.
28. Como editor, quero controlar o detalhe, o raio de contexto aberto e a visibilidade das camadas, para reduzir ruído sem mudar os dados.

### Selecionar, editar e salvar

29. Como editor, quero selecionar por clique, alternar células, arrastar um retângulo, seguir uma faixa e limpar a seleção, para editar conjuntos precisos.
30. Como editor, quero informar Geo X e Geo Y e escolher uma camada, para trabalhar diretamente em uma posição conhecida.
31. Como editor, quero ajustar dimensões e origem do pincel e ver quantas células estão ativas, para conferir o alcance real da próxima alteração.
32. Como editor, quero selecionar as 64 células de um bloco e editar células individuais de um bloco Simple, para aplicar correções locais sem modificar os vizinhos indevidos.
33. Como editor, quero ver as camadas da coluna com suas alturas e identificar uma camada inexistente, para evitar editar outro piso por engano.
34. Como editor, quero ver uma bússola e a máscara NSWE da célula ativa, para interpretar as direções abertas e bloqueadas sem depender apenas de cor.
35. Como editor, quero aplicar qualquer um dos 16 presets NSWE em um clique, para corrigir a passabilidade da seleção ativa.
36. Como editor, quero ajustar uma altura por digitação, incremento, arraste ou setas opcionais, para aplicar valores válidos à célula, ao pincel ou à seleção.
37. Como editor, quero ver o tipo e o estado do bloco e convertê-lo entre Simple, Complex e Multilayer, para controlar sua representação.
38. Como editor, quero restaurar apenas o bloco atual a partir da base, para desfazer suas alterações sem descartar o restante do trabalho.
39. Como editor, quero desfazer e refazer operações pelo teclado ou pela barra principal, para corrigir erros e conferir os efeitos no mapa.
40. Como editor, quero gravar no arquivo efetivamente aberto, no mesmo formato, com backup e resultado explícito, para recuperar a versão anterior se necessário.
41. Como usuário da distribuição Windows, quero continuar usando o executável e o atualizador existentes, para receber a nova interface sem alterar meu processo de instalação.

## Implementation Decisions

### Contratos e ordem de migração

- **Decisão do usuário:** substituir egui por GPUI e usar as duas referências visuais como direção do redesign. Preservar a funcionalidade do editor. As escolhas visuais mensuráveis abaixo são a proposta de design da especificação, não uma exigência de reprodução pixel a pixel.
- **Primeira entrega obrigatória:** provar o viewport real em GPUI no Windows antes de migrar os componentes. Fixar versões compatíveis de GPUI e gpui_platform, verificar a versão mínima de Rust declarada (1.85), MSVC, Windows SDK e compilação dos shaders em release. Começar com wgpu 0.19; não acoplar a troca da UI a uma atualização geral do renderer.
- **Hipótese a validar, não integração comprovada:** usar uma janela filha Win32 sem moldura, contida na área que o layout GPUI reservar para o viewport, com superfície wgpu própria. GPUI 0.3 usa Direct3D 11 no Windows; não presumir que aceita texturas externas wgpu nem que um painel do pai possa cobrir uma janela filha. A solução deve ser percebida como uma janela única e manter um único ciclo de eventos da aplicação.
- A prova usa uma região real, câmera, picking, menus, tooltips, um diálogo sobre a área do mapa e redimensionamento em DPI fracionário. Validar recorte, ordem das superfícies, foco, captura relativa, atalhos, minimizar/restaurar, encerramento e desempenho. Um menu encoberto, clique que atravesse um diálogo ou cópia integral de pixels via CPU por quadro reprova a integração. Não avançar com uma solução degradada; reavaliar a composição se a hipótese falhar.
- Preservar a proibição de código inseguro na biblioteca. Preferir APIs seguras. Uma ponte nativa que exija código inseguro próprio, um fork permanente ou a perda de suporte de plataforma existente requer decisão explícita antes de adotá-la. Windows é o alvo documentado de distribuição; isso não autoriza remover outros alvos.
- Após a prova, separar sessão, comandos, entrada e renderer dos widgets; implementar os componentes e a janela; migrar abertura e carregamento; conectar workspace e navegação; migrar edição e salvamento; concluir a comparação visual, funcional e de desempenho. A versão anterior serve de referência durante a transição, não de segunda interface na entrega.
- Encerrar a migração sem egui, egui-wgpu ou egui-winit. Retirar winit se a integração final não o exigir. Atualizar a documentação visual e de uso que descreve a interface substituída.

### Responsabilidades e estado

- GPUI controla janela, layout, foco, comandos, atalhos, diálogos da aplicação e atualização reativa. A sessão mantém o projeto ativo, a seleção, a camada, o pincel, os filtros e o estado das operações. O documento é a única fonte dos dados editáveis e do histórico. O renderer mantém câmera, cena, pipelines, superfícies, overlays e picking. Tipos visuais do framework não entram na matemática da edição.
- Menus, botões e atalhos disparam as mesmas ações com as mesmas condições de disponibilidade. Sem projeto não se edita nem se salva. Sem seleção ativa, não aplicar preset, altura, conversão ou restauração. A leitura do documento não depende do estado de um widget.
- Distinguir parâmetros em edição do projeto efetivamente carregado. Um seletor pendente impede outro seletor; cancelar não troca o caminho. A confirmação da variante alternativa pertence ao pedido que a originou. Aceitar altera o tipo e retoma o carregamento; recusar mantém a sessão anterior. Se nenhuma variante existe, informar a região e permitir correção. Não usar diálogo síncrono que bloqueie o ciclo de eventos.
- Abertura sem argumentos restaura preferências no formulário. `--input`, `--client-root` e `--type classic|normal` mantêm a precedência, validação e abertura direta atuais, inclusive a exigência do cliente quando há arquivo de entrada. Preservar ajuda, histórico local, atualização prévia à abertura e nome público `GeodataEditor.exe`.
- Carregar projeto e texturas em segundo plano. Durante a troca de projeto, manter a cena anterior visível e bloquear alterações, histórico e gravação por todas as entradas. Publicar documento, contexto de colisão e recursos preparados juntos; reiniciar câmera e seleção para o novo projeto. Em erro, manter os anteriores. Exibir atividade real, sem percentuais inventados.
- Distinguir a tarefa de texturas da troca de projeto. Falha de texturas não invalida o documento nem a visualização de colisão. Desativar durante a preparação mantém a opção desligada ao concluir e o resultado em cache para a próxima ativação do mesmo projeto. A conclusão de tarefas e seletores deve atualizar a UI mesmo sem nova entrada do usuário.

### Composição visual

- **Phoenix IDE:** adotar a abertura centralizada, o contraste discreto entre painéis, os separadores redimensionáveis e a distinção entre item selecionado e ação momentânea. **Patch Builder:** adotar o cabeçalho integrado, os campos de caminho escuros com ícone e seletor, o dourado comedido, os dados técnicos alinhados e a textura pontilhada suave apenas nas áreas de fundo. Não sobrepor essa textura ao mapa.
- Tema escuro padrão: fundo `#282828`, painéis `#222222`, áreas rebaixadas `#171717`, bordas `#383838`, destaque `#EBC785`, texto `#E8E8E8`, texto secundário `#A3A3A3`, hover `#333333`, seleção persistente `#414141`, sucesso `#78D69B`, erro `#F28B82`. Tema claro com os mesmos papéis, hierarquia e controles, contraste próprio e preferência persistida. Reservar dourado à identidade e a destaques pontuais; preservar as cores semânticas do mundo, inclusive ciano de abertura, vermelho de bloqueio e amarelo de seleção.
- Inter para a interface e JetBrains Mono para caminhos, máscaras e telemetria. Corpo 13–14 px lógicos, apoio 12, títulos de seção 14 semibold, abertura 26 semibold. Ícones vetoriais 16–18, controles 30–34 de altura, espaçamento base 4, raios 5 nos botões e 8–10 nos painéis. Embarcar fontes e ícones com licenças apropriadas, sem instalações ou downloads extras. Usar uma família vetorial coerente e desenhos próprios para camadas e NSWE.
- Componentes compartilhados para ações primárias, secundárias, discretas e destrutivas, botões de ícone, toggles, checkboxes, controles segmentados, entradas numéricas, seletores, menus, tooltips, abas, seções, divisores, progresso, alertas e confirmações. Distinguir repouso, hover, pressionado, selecionado, desabilitado e foco visível. Ícones sem rótulo visível têm nome e tooltip. Transições de 100–150 ms apenas para comunicar mudanças, respeitando redução de movimento e sem atrasar ações.
- **Abertura:** formulário central com título “Abrir projeto”, orientação curta, pasta do cliente, controle Normal/Classic, arquivo, pacote esperado, validação e ação “Carregar projeto”. Caminhos truncados revelam o valor completo. Não mostrar inspector vazio, telemetria fictícia ou múltiplos botões equivalentes de abertura.
- **Workspace:** cabeçalho compacto integrado com identidade, versão, arquivo, indicação de alterações, menu de aplicação, abrir, desfazer, refazer, salvar em destaque, tema e controles de janela. Preservar arraste, duplo clique e Windows Snap. Não criar coluna esquerda permanente. O viewport ocupa a área flexível com toolbar própria; controles continuam acessíveis quando falta largura.
- Painel direito inicialmente próximo de 350 px, redimensionável, com rolagem independente e seções recolhíveis. Abas: **Inspector** (seleção, pincel, camadas, altura, NSWE e bloco), **Visualização** (detalhe, filtros, contexto e visibilidade) e **Projeto** (cliente, geodata, tipo e troca). Não duplicar estado entre toolbar, menus e abas.
- Barra de status compacta com região, Geo X/Y, camada, bloco, total selecionado, blocos alterados, câmera em coordenadas do cliente e estado da operação. Em janela estreita, priorizar contexto e mensagens, mantendo o restante consultável. Expor mensagens completas, inclusive falhas e resumo da gravação. O contador de blocos modificados em relação à base não deve ser confundido com alterações ainda não gravadas: salvar com sucesso marca a revisão gravada sem redefinir a base de restauração; falha não limpa o indicador de pendência. Desfazer/refazer até a revisão salva deve refletir esse estado.

### Entrada e edição

- Manter `Ctrl+O` para abertura, `Ctrl+S` para salvar, `Ctrl+Z` e `Ctrl+Y` para histórico. No mapa, `Esc` limpa a seleção; `W/A/S/D` movimentam, `Q/E` descem/sobem, `Shift` acelera, `Home` restaura, roda aproxima/afasta e arraste direito gira. Dois botões elevam ou descem a câmera em qualquer ordem de pressão, cancelando o clique de seleção pendente.
- O mapa só recebe entrada pertinente à sua região e foco. Campos, menus e diálogos têm precedência sobre atalhos conflitantes. Perder foco, minimizar ou encerrar a captura libera cursor, botões e teclas; não deixar movimento residual. Nenhum clique em um painel seleciona o que está atrás dele.
- Usar a mesma área útil para projeção, renderização e picking, convertendo uma única vez entre coordenadas lógicas e físicas. A superfície respeita mudanças de layout e escala, limites mínimos, tamanho zero durante minimização e restauração sem distorção. Selecionar a primeira camada realmente atingida, respeitando os filtros atuais.
- Clique aplica o pincel; `Shift` com clique alterna a célula e com arraste seleciona o retângulo; `Ctrl` com os extremos segue a faixa existente com o comportamento atual de linha quando necessário. Preservar Geo X/Y de 0 a 2047, dimensões de 1 a 256 por eixo, origens esquerda/centro/direita, limites do mapa e contagem da seleção efetiva.
- Mostrar camadas e alturas da coluna, permitir isolar a selecionada e avisar quando a camada visível não existir. Entradas numéricas aceitam digitação, arraste e incremento/decremento. Altura respeita os limites do documento e múltiplos de oito; setas cima/baixo alteram oito unidades apenas com a opção habilitada e o mapa em foco.
- Exibir bússola vetorial, máscara de quatro bits e grade 4 × 4 de presets na ordem de 15 a 0. Direções abertas usam setas; bloqueadas têm traço de fechamento. Destacar a máscara da célula ativa, explicar cada combinação em tooltip e aplicar imediatamente aos alvos. Preservar o mapeamento direcional entre documento, inspector e ícones da cena.
- Manter a seleção da grade 8 × 8 na camada visível e a promoção automática de Simple quando a edição individual exigir. Mostrar tipo e estado do bloco, permitir conversões válidas e separar visualmente a restauração do bloco-base. Respeitar erros e histórico do documento.
- Preservar wireframe, culling, NSWE, texturas, detalhe 1:1/1:2/1:4/1:8, ocultação total dos overlays, filtro de áreas 100% livres, exibição de toda a geodata aberta ou contexto de 8/16/32/64 células. Manter a precedência e disponibilidade dos filtros, sem mutação do arquivo.
- Salvar usa a origem do documento ativo, nunca um caminho apenas selecionado no formulário. Preservar formato, gravação temporária, backup com sufixo `.bak` antes da substituição, relatório de alterações e tratamento de falha. Não alterar os contratos dos formatos nem o significado da restauração da base.

### Desempenho

- Preservar MSAA 4×, geometria de colisão, materiais e transparência do cliente, ordenação, descarte fora do campo de visão, recursos em cache e orçamento temporário de upload de 16 MiB com o tratamento atual de uploads individuais maiores.
- Preservar overlays incrementais em chunks de 16 × 16 blocos, buffers reutilizados, contador incremental e atualização tardia dos ícones NSWE ocultos. Ocultar todos os blocos é um filtro de desenho. Não copiar o documento por quadro, recriar geometria por interação visual ou transportar o framebuffer completo pela CPU.
- Atualizar a interface por mudança de estado e manter quadros contínuos quando houver movimento ou atividade que exija animação. Não depender de redesenho perpétuo para descobrir conclusão de tarefas. Medir custo ocioso e fluidez em release.

## Testing Decisions

**Interfaces confirmadas pelo usuário:** comandos da sessão observados pelos efeitos no documento e no estado visível, complementados pelo aplicativo Windows real. Reutilizar os testes de arquivos e renderização existentes. Não exigir uma segunda suíte de janela GPUI simulada. Um bom teste verifica o resultado para o usuário, não a árvore de widgets, nomes de componentes, callbacks internos ou constantes de estilo isoladas.

- **Sessão e documento:** exercitar abertura sem projeto, restauração do histórico, argumentos válidos e inválidos, seletores cancelados, ambos os tipos de mapa, apenas a variante alternativa (aceitar e recusar), nenhuma variante, erro após um projeto já aberto e troca bem-sucedida. Conferir estado, bloqueio das ações e identidade do documento salvo. Verificar conclusão sem interação e desligamento de texturas antes de a preparação terminar. Reaproveitar os casos existentes de escolha de pacote e preparação do projeto.
- **Edição observável:** partir de documentos controlados e conferir endereços, alturas, máscaras e bytes resultantes. Cobrir extremos das coordenadas e pincéis, três origens, retângulo, faixa, bloco Simple, colunas com várias camadas, camada ausente, filtros, 16 máscaras, limites de altura, conversões, restauração, desfazer/refazer, salvar e falhar ao salvar. Conferir a diferença entre estado gravado e bloco alterado em relação à base. Aproveitar os testes atuais de seleção, rotas, documento, backup e integração de abertura/edição/reabertura.
- **Renderer:** preservar testes de projeção e picking com limites de painel, escala e superfície reduzida, seleção de degraus e camadas, atlas NSWE, filtros, chunks, recorte e materiais. Usar os testes de GPU existentes de câmera, transparência, opacidade e composição quando houver adaptador. Não substituir a prova do viewport incorporado por uma imagem renderizada fora da janela.
- **Aplicativo real:** registrar capturas da abertura, mapa, seleção multilayer, grade NSWE, carregamento, erro e tema claro. Comparar com as duas referências: hierarquia das superfícies, caminhos legíveis, ações distinguíveis, mapa dominante e ausência de controles cortados. Validar janela reduzida, maximizada e restaurada, redimensionamento do inspector, troca de monitor e escalas 100%, 125%, 150% e 200%. Clicar em pontos identificáveis antes e depois de cada mudança e conferir a célula. Verificar arraste, Snap, duplo clique, teclado, perda de foco, captura nas duas ordens de botões, menus e confirmações sobre a cena.
- **Dados reais:** usar cliente e geodata locais com histórico isolado em perfil temporário. Exercitar o carregamento completo do worker, colisão, overlays e texturas; validar regiões Normal e Classic. Editar somente cópias temporárias dos três formatos, salvar, reabrir e verificar os bytes do backup e a integridade dos originais. Registrar pré-requisitos ausentes como validação pendente, nunca como aprovação.
- **Comparação de desempenho:** capturar a linha de base antes da substituição e repetir em release na mesma máquina, GPU, resolução útil, escala, região, câmera, percurso e filtros, após aquecimento. Comparar cena com colisão e cena texturizada, anotando mediana e percentil 95 do tempo por quadro. Meta inicial para cada medida: no máximo 10% acima da referência. Comparar também CPU em repouso e verificar que a UI responde durante o carregamento. Investigar desvios antes da transição definitiva.
- **Entrega:** verificar compilação, testes afetados e empacotamento Windows. Executar o artefato distribuível sem fontes externas, conferir nome, ícone, versão, argumentos, histórico e compatibilidade com os testes de seleção e validação do atualizador, sem publicar uma release. Conferir a ausência das dependências egui e de um segundo caminho de UI no produto final.

## Out of Scope

- Reescrever formatos de geodata, parser Unreal, regras de passabilidade, shaders ou motor 3D como objetivo independente.
- Alterar as cores semânticas das células ou adicionar ferramentas de edição alheias à migração.
- Projetos simultâneos, árvore de arquivos permanente à esquerda, terminal, Git, build ou deploy inspirados nas referências.
- Introduzir carregamento remoto de recursos visuais, cópia integral de frames pela CPU, um segundo event loop ou dois frameworks de UI na distribuição definitiva.
- Redesenhar o protocolo de atualização, publicar uma release ou migrar manualmente dados existentes.

## Further Notes

Referências visuais fornecidas na conversa: Phoenix IDE na tela de nova sessão e Patch Builder na comparação de arquivos. A primeira orienta a organização do workspace; a segunda, os controles e a identidade. Os exemplos de região, altura e contadores dos desenhos do plano são ilustrativos, não valores fixos.

A integração gráfica é o primeiro risco a resolver, não uma prova já executada. Consultar a [documentação oficial do GPUI no Windows](https://gpui.rs/docs/platforms/windows/), as discussões sobre [composição de uma cena externa](https://github.com/zed-industries/gpui/issues/14) e [GPUI em uma textura do host](https://github.com/zed-industries/gpui/issues/11), e o [contrato de janelas filhas do Windows](https://learn.microsoft.com/en-us/windows/win32/winmsg/window-features#child-windows) ao validar a versão fixada.

A especificação está pronta para execução por `/phoenix-implement-plan`. A execução decide a divisão em tickets e registra a evidência de cada etapa na branch atual. Esta publicação local não implementa a migração nem autoriza uma publicação externa.
