# 02: Desacoplar uma edição completa da UI

Status: done

Fonte: [Spec](../spec.md), histórias 11–13, 29, 35, 39–40 e contratos correspondentes.

Entrega: Prefatorar a seleção, aplicação, desfazer e gravação por uma sessão única, liberando a substituição dos widgets sem duplicar o documento.

Bloqueado por: 01

## Critérios de aceite

- [x] A UI existente ainda seleciona, aplica, desfaz e refaz pelo mesmo caminho de comandos.
- [x] Sessão e matemática de picking independentes de tipos de widgets. Renderer e tarefas mantêm o mesmo comportamento.
- [x] Salvar no documento ativo distingue revisão gravada e diferenças da base, inclusive em erro, undo e redo.

## Evidências de implementação

[Registro de execução](../execution.md)
