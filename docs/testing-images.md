# Pruebas — imágenes, assets y máscaras

> **Nota:** `test-assets/yoshi.jpg` es un fixture local de pruebas y está en `.gitignore` (es arte de Nintendo; no se publica). Coloca tu copia en `test-assets/yoshi.jpg` para reproducir estas pruebas; el test automático se salta si no está.

Esta guía usa la imagen `test-assets/yoshi.jpg`: **735 × 1027 px, JPEG, 56 735 bytes**.

## 1. Pruebas automáticas

Ejecuta desde la raíz del proyecto:

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets
cargo fmt --all -- --check
```

Resultado esperado:

- **29 tests pasan**: 22 de `danva-core` y 7 de `danva`.
- Clippy termina sin warnings.
- `fmt` no reporta cambios.

Tests nuevos que puedes ejecutar por separado:

```powershell
# Importa el JPEG de Yoshi, verifica 735×1027 y que el RenderImage exista
cargo test -p danva assets::tests::imports_the_yoshi_fixture

# Verifica deduplicación por contenido y rechazo de bytes inválidos
cargo test -p danva assets::tests

# Verifica el cálculo de DPI efectivo
cargo test -p danva editor::tests::effective_dpi_scales_with_placed_width

# Verifica que las esquinas conservan la proporción y anclan la esquina opuesta
cargo test -p danva editor::tests::corner_resize

# Verifica que el campo mask sobrevive a duplicar una imagen
cargo test -p danva-core duplicating_an_image_preserves_its_mask

# Regresión de color: gpui RenderImage debe recibir BGRA, no RGBA
cargo test -p danva assets::tests::render_image_uses_bgra_byte_order
```

## 2. Abrir Yoshi desde la terminal

```powershell
cargo run -p danva -- "test-assets/yoshi.jpg"
```

Comprueba en el inspector:

| Campo | Esperado |
| --- | --- |
| Capa | `yoshi`, con icono de imagen |
| Nativa | 735 × 1027 px |
| Tamaño colocado | 735 × 1027 px (entra nativo; no se agranda) |
| Posición | Centrada en la página A4 (X ≈ 873, Y ≈ 1241) |
| DPI efectivo | 300 dpi, en verde |
| Archivo | `yoshi.jpg · 0.1 MB` |
| Colores | Iguales al visor de Windows: botas naranjas, caparazón rojo |
| Advertencia | Ninguna |

La imagen tiene fondo claro, no transparencia. Es correcta para probar la importación; el recorte de fondo llegará con la IA.

### Regresión de color BGRA

gpui pinta las imágenes desde bytes **BGRA**, pero `image::Frame` envuelve un buffer **RGBA**. Si se pasa directo, el rojo y el azul se intercambian: las botas naranjas se ven azules y el caparazón rojo se ve azul. El AssetStore ahora intercambia los canales R/B antes de crear el `RenderImage`, y el test `render_image_uses_bgra_byte_order` lo verifica con un píxel rojo puro.

## 3. Drag & drop desde el Explorador

1. Cierra cualquier instancia anterior y abre la app sin argumentos:

   ```powershell
   cargo run -p danva
   ```

2. Abre el Explorador de Windows en `test-assets`.
3. Arrastra `yoshi.jpg` y suéltalo **en cualquier parte de la ventana de Danva**.
4. Esperado:
   - se crea la capa `yoshi`,
   - la imagen queda seleccionada y centrada,
   - el inspector muestra 735 × 1027 y 300 dpi,
   - no aparece ningún aviso de error.

Si sueltas un archivo que no es una imagen (por ejemplo `README.md`), el intento de decodificación falla y la barra inferior muestra un aviso en rojo. La app sigue funcionando.

## 4. Botón e importación con `I`

1. Pulsa `I` o haz clic en **+ Importar imagen**.
2. Debe abrirse el diálogo nativo de Windows con el título **“Importar imagen”**.
3. Pulsa `Esc` para cancelar: el diálogo se cierra y Danva recupera el foco.
4. Repite y elige `test-assets/yoshi.jpg`: se añade otra capa con la misma imagen.

El diálogo acepta PNG, JPG/JPEG, JFIF, WebP, BMP y TIFF.

## 5. Proporción bloqueada

1. Selecciona la imagen.
2. Arrastra una **esquina** para agrandarla.
3. Esperado:
   - la relación 735:1027 se mantiene,
   - la esquina opuesta queda anclada,
   - el DPI efectivo cambia.

Ejemplo: si duplicas el ancho a **1470 px**, el alto debe quedar en **2054 px** y el DPI efectivo en **150 dpi**; aparecerá la advertencia roja de resolución baja.

4. Mantén **Shift** mientras arrastras una esquina: la proporción se libera y la imagen puede deformarse a propósito.

## 6. DPI efectivo y avisos

Con Yoshi nativo: **300 dpi**.

| Ancho colocado | Alto esperado | DPI efectivo | Estado |
| --- | --- | --- | --- |
| 735 | 1027 | 300 | Verde |
| 1102 | 1540 | ≈200 | Ámbar: “Por debajo de 300 dpi” |
| 1470 | 2054 | 150 | Rojo: “Resolución baja para impresión” |

La fórmula es:

```text
dpi_efectivo = ancho_nativo_px × dpi_documento / ancho_colocado
```

## 7. Assets y deduplicación

Para una prueba limpia, cierra Danva y borra la caché de assets:

```powershell
Remove-Item -Recurse -Force "$env:LOCALAPPDATA\Danva\assets" -ErrorAction SilentlyContinue
```

1. Abre Danva e importa Yoshi una vez.
2. Comprueba:

   ```powershell
   Get-ChildItem "$env:LOCALAPPDATA\Danva\assets"
   ```

   Debe haber **un archivo `.img`** de 56 735 bytes. El nombre es un hash BLAKE3 del contenido.
3. Importa el mismo `yoshi.jpg` otra vez.
4. Debe aparecer una segunda capa, pero **el número de archivos no aumenta**: el AssetStore reutiliza el mismo asset por hash.
5. La primera vez se copia el original a `%LOCALAPPDATA%\Danva\assets`; el documento y el historial solo guardan el ID.

## 8. Capas, visibilidad y undo

Con Yoshi importado:

1. `Ctrl+D` duplica la capa.
2. El contador de capas sube a 2.
3. Pulsa el punto de visibilidad de una capa: la imagen se oculta/muestra.
4. `Ctrl+]` / `Ctrl+[` cambian el orden.
5. `Ctrl+Z` deshace el último cambio; `Ctrl+Shift+Z` lo rehace.
6. `Supr` elimina la selección; `Ctrl+Z` la recupera.

## 9. Máscaras

La **UI de máscaras todavía no existe**. Lo que está implementado es el contrato del modelo:

- `ImageContent` tiene `mask: Option<AssetId>`.
- Al duplicar una imagen, el ID de la máscara se conserva.
- El test `duplicating_an_image_preserves_its_mask` verifica ese comportamiento.

La máscara visible, el pincel de refinamiento y “quitar fondo” pertenecen a la fase de IA local.

## 10. Qué queda fuera de esta fase

- Guardar/abrir documentos.
- Exportar PNG/PDF.
- Máscara editable y quitar fondo.
- Upscale y vectorización.
- Rotación y multi-selección.

## 11. Troubleshooting

- **No aparece el diálogo de importar:** comprueba que la app tenga foco y vuelve a pulsar `I`.
- **El drop no hace nada:** suelta dentro del contenido de la ventana, no sobre la barra de título de Windows; verifica que el archivo sea una imagen decodificable.
- **“No se pudo decodificar la imagen”:** el archivo está corrupto o el formato no está soportado por la build actual (PNG, JPG, WebP, BMP, TIFF).
- **El archivo `.img` no aparece:** la escritura en `%LOCALAPPDATA%\Danva\assets` puede fallar por permisos; la imagen igual funciona en memoria durante la sesión.
- **El DPI no cambia:** asegúrate de haber seleccionado la imagen y de arrastrar un tirador; la posición y el tamaño se reflejan en el inspector.
