# Lira — guía de marca

**Idea:** una onda de voz que se aplana en un renglón de texto y se resume en dos líneas: audio → transcripción → resumen.

## Archivos
| Archivo | Uso |
|---|---|
| `lira-symbol.svg` | Símbolo maestro (≥ 48 px) |
| `lira-symbol-small.svg` | Corte para 16–32 px: trazo más grueso, un renglón |
| `lira-horizontal.svg` / `lira-stacked.svg` | Símbolo + logotipo |
| `lira-wordmark.svg` | Logotipo "lira" en trazos (sin fuente) |
| `lira-app-icon.svg`, `bundle/Lira.icns` | Ícono de macOS (el `.icns` usa el corte chico en 16/32) |
| `variants/` | Negro, blanco y azul a una tinta |
| `board/` | Presentación con mockups |

## Color
| Nombre | HEX | Uso |
|---|---|---|
| Tinta Lira | `#14161B` | Símbolo y logotipo (`BRAND_INK` en `theme.rs`) |
| Onda | `#5B9BF7` | Solo la onda del ícono de app, sobre tinta |
| Blanco | `#FFFFFF` | Versión invertida |
| Azul acción | `#0B63D6` | Versión a una tinta opcional; en la UI es el color de acción, no de marca |

## Construcción
- Lienzo de 256, trazo único de 18 con terminales redondas; el logotipo usa el mismo trazo.
- Espacio libre: la altura de la onda (≈ 74 / 256) alrededor de todo el logo.
- Tamaño mínimo: símbolo 16 px (corte chico debajo de 32 px), logotipo horizontal 80 px de ancho.

## No hacer
- Cambiar el grosor del trazo o redondear de otra forma las puntas.
- Poner la onda en color fuera del ícono de app, o usar degradados y sombras.
- Reordenar las líneas o alargar la onda.
- Usar el logo con fuente en lugar del logotipo trazado.
