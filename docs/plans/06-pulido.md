# Plan 06: Pulido (búsqueda, exportar, regenerar, reintentos y citas)

Referencia: [PRODUCTO.md](../PRODUCTO.md) §3.2, §3.5, §7 y §10. Depende del [plan 05](05-ui.md).

## Contexto

Con el flujo completo funcionando (plan 05), faltan las funciones que convierten Lira en una herramienta de uso diario: encontrar una reunión antigua, sacar la nota fuera de la app, rehacer un resumen sin volver a transcribir, recuperarse de fallos por etapa y comprobar de dónde sale cada punto del resumen con las citas numeradas. Las citas entran en v1 (supuesto de §10). El plan 04 ya devuelve los ids de segmento.

## Objetivo

Cerrar la v1: búsqueda de texto completo, exportar a Markdown, regenerar el resumen, reintentar por etapa, citas ①②③ navegables, renombrar hablantes, política de retención y atajos. Termina con la medición final contra §7.

## Alcance

**Dentro**: lo que dice el objetivo.

**Fuera**
- Sincronización, compartir y calendarios (no objetivos de §1).
- Transcripción en vivo.

## Crates y versiones

No añade dependencias nuevas. Usa `rusqlite` (FTS5), gpui y `lira-llm`. Opcional: `pulldown-cmark` solo si se renderiza Markdown en Notas.

## Archivos y módulos

- `crates/lira-store/src/search.rs`: `search(query) -> Vec<SearchHit { meeting_id, field, snippet }>` con `MATCH`, `snippet()` y `bm25()`. La consulta se tokeniza con `unicode61 remove_diacritics 2`, para que "reunion" encuentre "reunión".
- `crates/lira-store/src/export.rs`: `export_markdown(meeting_id) -> String`.
- `app/src/windows/search.rs`: resultados en la barra lateral.
- `app/src/windows/meeting_view.rs`: menú ⋯ con Regenerar resumen, Exportar, Reintentar, Renombrar hablantes y Eliminar.
- `app/src/tabs/summary.rs`: citas.
- `app/src/tabs/transcript.rs`: `scroll_to_item` y resaltado del segmento.
- `app/src/dialogs/{regenerate.rs, rename_speakers.rs, confirm_delete.rs}`.
- `crates/lira-pipeline` y `app/src/orchestrator.rs`: punto de entrada por etapa.

## Pasos

1. **Búsqueda FTS5.**
   - ⌘K o ⌘F enfocan la búsqueda y escribir cambia la barra lateral a "N resultados".
   - Cada fila: título, fecha · campo donde coincide ("en la transcripción"), y un fragmento con la coincidencia en Body Strong.
   - La primera fila se resalta con #E8F0FC y Enter la abre.
   - Al abrir un resultado de transcripción, se salta al segmento.
   - Los triggers del plan 05 se prueban con inserción, edición y borrado.
2. **Exportar a Markdown.** `# Título`, fecha y duración, `## Resumen`, `## Elementos de acción` (`- [ ]` / `- [x]`, con responsable), `## Decisiones`, `## Notas` y `## Transcripción` (`**[mm:ss] Hablante:** texto`). Las citas se exportan como `[^S12]` con notas al pie que contienen el texto del segmento. Se guarda con un panel de guardado nativo (`cx.prompt_for_new_path`) y hay un "Copiar como Markdown" en el menú.
3. **Regenerar resumen.**
   - Diálogo con proveedor y modelo (los de Ajustes por defecto) e instrucciones adicionales en texto libre.
   - Lanza solo la etapa `Summarizing` sobre los segmentos guardados.
   - El resumen anterior se conserva en la tabla `summary`, que es un historial, y se puede volver a él desde ⋯ → "Versiones del resumen".
   - El estado de las casillas de acciones se pierde al regenerar; se avisa en el diálogo.
4. **Reintento por etapa.**
   - El orquestador expone `retry(meeting_id, Stage)`:
     - `Processing` vuelve a ejecutar el pipeline desde los WAV.
     - `Summarizing` usa los segmentos guardados.
   - El banner de error y el ⋯ del historial muestran "Reintentar transcripción" o "Reintentar resumen" según `failed_stage`.
   - Si el audio ya se borró, el reintento de `Processing` queda deshabilitado con su explicación.
5. **Citas numeradas.**
   - En Resumen, cada `key_point`, `action_item` y `decision` muestra sus citas como círculos ①②③. Es un componente de 16 px con radio completo, fondo #E8F0FC y número en el azul de acción, numerado por orden de aparición en toda la nota.
   - Tooltip con el texto del segmento citado (420 px como máximo).
   - Clic: cambia a Transcripción, `scroll_to_item(idx)` y resalta la fila con #E8F0FC durante 1,5 s (fundido de opacidad de 180 ms).
   - Una cita a un id que no existe no se muestra (el plan 04 ya las filtra).
6. **Renombrar hablantes.** Diálogo con la lista `Persona N` → campo de nombre. Se actualiza `speaker.display_name` sin tocar los segmentos. La transcripción, el export y los futuros resúmenes usan el nombre. Un aviso ofrece regenerar el resumen para que use los nombres nuevos.
7. **Retención del audio.**
   - Con "Borrar tras procesar", los WAV se borran **solo** cuando la reunión llega a `Ready` y la transcripción está guardada en la base.
   - `audio_retained = false`.
   - En Ajustes, "Liberar espacio" borra el audio de las reuniones `Ready` antiguas y muestra cuánto espacio se libera.
8. **Eliminar reunión.** Confirmación (botón Peligro, a la izquierda del pie). Borra las filas, la entrada de FTS y la carpeta `meetings/<id>/`.
9. **Atajos completos.**
   - ⌘K/⌘F búsqueda, ⌘N grabar, ⌘⇧P pausar, ⌘1/2/3 pestañas, ⌘E exportar, ⌘R regenerar, ⌘⌫ eliminar (con confirmación), Esc cancelar.
   - Las pistas de atajo se muestran en los tooltips y en los menús.
10. **Medición final.** Se repite la tabla de §7 de PRODUCTO.md con datos reales y se reemplazan las estimaciones.

## Riesgos

- **FTS5 y acentos.** Sin `remove_diacritics`, la búsqueda en español falla. Hay un test con "reunión" y "reunion".
- **`scroll_to_item` con filas de alto variable.** `uniform_list` exige alto fijo. Si las filas largas se ajustan en varias líneas, se cambia a `list` (alto variable) con `ListState::scroll_to_reveal_item`.
- **Regenerar con otro modelo** puede citar con otra granularidad; las citas siempre son ids de segmento, así que no se rompen.

## Verificación

1. `cargo test --workspace`: búsqueda (acentos, ranking, triggers), export (snapshot de una reunión de ejemplo), retención (no borra si el estado no es `Ready`) y reintentos (`Processing` falla y luego tiene éxito; `Summarizing` no vuelve a ejecutar el ASR).
2. **Punta a punta con una reunión real de 45 min** en `Lira.app`:
   - Grabar con 2 pausas y 5 notas.
   - Esperar `Ready` y registrar los tiempos por etapa.
   - Comprobar 5 citas: el clic lleva al segmento correcto y lo respalda.
   - Renombrar 2 hablantes y regenerar con otro proveedor: el resumen usa los nombres.
   - Buscar una palabra de la transcripción sin tilde: aparece la reunión.
   - Exportar y abrir el `.md` en un visor: se lee bien.
   - Simular un error del LLM (clave inválida) → Reintentar resumen tras corregirla, sin volver a transcribir.
3. Medición con `/usr/bin/time -l` e Instruments (Allocations): la tabla de §7 queda con valores reales. Pico de procesamiento por debajo de 2,5 GB y app en reposo por debajo de 200 MB.

## Criterio de terminado

- Todas las acciones de §3.5 están disponibles desde el historial y la vista de reunión.
- Las citas navegan correctamente, la búsqueda encuentra con y sin acentos y la retención nunca borra audio de una reunión que no esté `Ready`.
- La tabla de §7 tiene mediciones reales y no queda ningún punto abierto en §10.
