# 01: Provar composição do mapa no Windows

Status: done

Fonte: [Spec](../spec.md), histórias 14, 21–25 e contratos correspondentes.

Entrega: Abrir uma região real com GPUI e a cena wgpu, validando a integração antes de reconstruir qualquer componente.

Bloqueado por: Nenhum

## Critérios de aceite

- [x] Registrar máquina, versões fixadas, SDK, MSVC, mínimo de Rust e baseline em release para colisão e texturas.
- [x] Mapa, câmera e picking reais, menu, tooltip e diálogo com recorte, foco e entrada corretos em DPI fracionário.
- [x] Captura relativa, atalhos, minimizar, restaurar, redimensionar e encerrar sem resíduos, segundo loop ou readback por quadro.
- [x] Comparar mediana e p95 (meta até +10%) e CPU ociosa. Preservar segurança e plataformas ou obter decisão explícita.

## Evidências de implementação

[Registro de execução](../execution.md)
