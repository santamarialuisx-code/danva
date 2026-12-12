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

- **35 tests pasan**: 22 de `danva-core`, 9 de `danva` y 4 de `danva-ai`.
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

# Verifica que la máscara y el SVG sobreviven a duplicar una imagen
cargo test -p danva-core duplicating_an_image_preserves_its_mask_and_vector

# Regresión de color: gpui RenderImage debe recibir BGRA, no RGBA
cargo test -p danva assets::tests::render_image_uses_bgra_byte_order

# Un asset RGBA derivado conserva la transparencia
cargo test -p danva assets::tests::inserted_rgba_keeps_transparency

# U2-Net acepta assets sin extensión y reutiliza la sesión (requiere modelo y Yoshi locales)
cargo test -p danva-ai remove_background_accepts_extensionless_assets

# VTracer genera un SVG sin modelo
cargo test -p danva-ai vectorize_generates_an_svg_without_a_model

# Real-ESRGAN 2× (requiere realesrgan-x4plus.onnx local; usa DirectML si está)
cargo test -p danva-ai upscale_uses_the_local_realesrgan_model

# El matte blanco del recorte no se convierte en borde opaco
cargo test -p danva-ai vectorize_discards_the_soft_matte_halo

# El AssetStore deduplica SVG y escribe el archivo
cargo test -p danva assets::tests::inserted_svg_dedupes_and_writes_a_vector_file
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

La imagen tiene fondo claro, no transparencia. Es correcta para probar la importación y también el recorte de fondo con IA (ver sección 9).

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

## 9. Ajustes → Modelos de IA

1. Abre Danva y pulsa el **engranaje ⚙** de la barra superior.
2. Esperado:
   - pantalla **Modelos de IA**;
   - tarjeta **U2-Net** con `Quitar fondo · 176 MB · Apache-2.0`;
   - tarjeta **Real-ESRGAN x4plus** con `Subir resolución · 34 MB · BSD-3-Clause`;
   - estado **Instalado** en verde si los modelos ya están en `%LOCALAPPDATA%\Danva\models`.
3. Si no están instalados, pulsa **Descargar U2-Net (176 MB)** o **Descargar Real-ESRGAN (34 MB)**. La tarjeta muestra el progreso y el estado pasa a **Instalado** al terminar.
4. **Eliminar modelo** borra el archivo; el botón de descarga vuelve a aparecer.
5. **← Volver** regresa al editor.

La descarga usa `curl.exe`, se escribe primero en un archivo `.part` y se verifica el **SHA-256** antes de moverlo a su ruta final. Después de instalar los modelos, Danva funciona sin internet.

Archivos esperados:

```powershell
Get-ChildItem "$env:LOCALAPPDATA\Danva\models" | Select-Object Name, Length
```

- `u2net.onnx` → 175 997 641 bytes.
- `realesrgan-x4plus.onnx` → 33 732 421 bytes.

## 10. Quitar fondo con U2-Net

1. Importa Yoshi y selecciónalo.
2. En el inspector, la tarjeta **IA LOCAL** debe mostrar **U2-Net listo**.
3. Pulsa **Quitar fondo**. La inferencia corre en segundo plano; la UI sigue respondiendo y el estado muestra **Procesando…**.
4. Esperado al terminar:
   - el archivo pasa a **`yoshi.jpg (sin fondo) · 0.4 MB`**;
   - aparecen **Quitar fondo** y **Restaurar original**;
   - la barra inferior muestra **Fondo quitado con U2-Net**.
5. **Restaurar original** vuelve a `yoshi.jpg · 0.1 MB`, sin botón de restaurar.
6. Vuelve a quitar el fondo y pulsa `Ctrl+Z`: el documento vuelve al estado anterior.

El recorte conserva el tamaño nativo (735 × 1027 px). El fondo queda con alfa real, no pintado de blanco.

### Comprobar el alfa del asset derivado

```powershell
Add-Type -AssemblyName System.Drawing
$file = Get-ChildItem "$env:LOCALAPPDATA\Danva\assets" -File |
  Sort-Object LastWriteTime -Descending | Select-Object -First 1
$bmp = [System.Drawing.Bitmap]::FromFile($file.FullName)
"$($bmp.Width)x$($bmp.Height) corner=$($bmp.GetPixel(0,0).A) center=$($bmp.GetPixel([int]($bmp.Width/2), [int]($bmp.Height/2)).A)"
$bmp.Dispose()
```

Esperado: **`735x1027 corner=0 center=255`**. La esquina es transparente y el centro (el personaje) es opaco.

## 11. Vectorizar a SVG con VTracer

1. Importa Yoshi y selecciónalo. Si vas a imprimir en franela o taza, pulsa antes **Quitar fondo** para que el SVG no incluya el fondo blanco.
2. En **IA LOCAL → Vectorizar**, pulsa **Vectorizar SVG**. No necesita modelo ni GPU.
3. Esperado al terminar:
   - estado **SVG listo** en verde;
   - **Archivo** sigue mostrando `735 × 1027 px` y **300 dpi**;
   - aparece una fila **Vectorial · SVG · NN KB**;
   - botón **Guardar SVG…**;
   - barra inferior: **SVG generado en `%LOCALAPPDATA%\Danva\vectors\…svg`**.
4. Haz zoom al 300–400 %: los bordes deben verse limpios, sin el pixelado de una imagen ampliada.
5. **Guardar SVG…** abre el diálogo nativo. Guarda `yoshi.svg` y ábrelo en el navegador o en Inkscape.
6. **Restaurar original** o `Ctrl+Z` vuelven a la imagen raster.

Los SVG se guardan con nombre hash en `%LOCALAPPDATA%\Danva\vectors` y se deduplican por contenido. El SVG conserva la transparencia del recorte; si la imagen original tiene fondo blanco, ese fondo también queda en el SVG.

Prueba de humo del archivo generado:

```powershell
$svg = Get-ChildItem "$env:LOCALAPPDATA\Danva\vectors" -Filter *.svg |
  Sort-Object LastWriteTime -Descending | Select-Object -First 1
Get-Content $svg.FullName -TotalCount 3
(Get-Item $svg.FullName).Length
```

Esperado: una cabecera XML, `<svg …>` con `width`/`height` y un tamaño de decenas de KB para una ilustración plana.

## 12. Subir resolución con Real-ESRGAN

1. Importa Yoshi y selecciónalo.
2. En **IA LOCAL → Subir resolución**, esperado:
   - **Real-ESRGAN listo** en verde;
   - `2× → 1470 × 2054 · 4× → 2940 × 4108`;
   - sugerencia **“300 dpi cubierto…”** porque Yoshi ya entra nativo.
3. Pulsa **Upscalear 2×**. El trabajo corre en segundo plano; la tarjeta muestra el porcentaje y una barra.
4. Esperado al terminar:
   - **Nativa: 1470 × 2054 px** y **600 dpi**;
   - **Archivo: `yoshi (2×) · 1.2 MB`**;
   - estado **Upscale ×2 listo · 1470 × 2054 px**;
   - aparece **Restaurar original**.
5. **Restaurar original** o `Ctrl+Z` vuelven a `yoshi.jpg · 0.1 MB`.
6. **Upscalear 4×** desde el original genera 2940 × 4108 px. El límite es **32 MP de salida 4×**, así que una imagen de más de ~2 MP mostrará un aviso.

Rendimiento observado con DirectML: un mosaico de 192×192 tarda ~0.36 s; con CPU ~4.1 s. Yoshi 735×1027 usa 35 mosaicos (5×7). Si DirectML no está disponible, la consola muestra el fallback y el trabajo continúa en CPU.

Comprobar el modelo instalado:

```powershell
$model = "$env:LOCALAPPDATA\Danva\models\realesrgan-x4plus.onnx"
Get-Item $model | Select-Object Length
(Get-FileHash -Algorithm SHA256 $model).Hash
```

Esperado: **33 732 421 bytes** y hash **249541812CD304F157C230E5019E2710C3AE91204E7F5BB292CD792B4A44CD0D**.

## 13. Flujo completo: upscale → fondo → SVG

1. Importa Yoshi y selecciónalo. Comprueba que U2-Net y Real-ESRGAN están instalados.
2. En el recuadro violeta **FLUJO COMPLETO**, pulsa **Procesar todo · ×2**.
3. La tarjeta muestra el progreso por etapas:
   - `Paso 1/3 · Upscale NN%`;
   - `Paso 2/3 · Quitando fondo…`;
   - `Paso 3/3 · Vectorizando…`.
4. Esperado al terminar:
   - **Nativa: 1466 × 2048 px** y **598 dpi**;
   - **Vectorial · SVG · 33 KB**;
   - barra inferior: **Flujo completo listo · ×2 · fondo · SVG**;
   - **Restaurar original** disponible y un solo `Ctrl+Z` revierte todo.
5. Haz zoom al 300–400 %: no debe aparecer el halo blanco/dentado del borde sticker anterior.
6. Pulsa **Guardar SVG…** para exportar el resultado.

El flujo usa el asset visible como entrada: si ya habías upscaleado, el siguiente paso conserva ese upscale. La limpieza del matte se hace **después** del reescalado del SVG para que el nuevo borde suave no se convierta en un contorno opaco.

## 14. Qué queda fuera de esta fase

- Guardar/abrir documentos.
- Exportar PNG/PDF.
- Máscara editable con pincel y vista antes/después.
- Rotación y multi-selección.

## 15. Troubleshooting

- **No aparece el diálogo de importar:** comprueba que la app tenga foco y vuelve a pulsar `I`.
- **El drop no hace nada:** suelta dentro del contenido de la ventana, no sobre la barra de título de Windows; verifica que el archivo sea una imagen decodificable.
- **“No se pudo decodificar la imagen”:** el archivo está corrupto o el formato no está soportado por la build actual (PNG, JPG, WebP, BMP, TIFF).
- **El archivo `.img` no aparece:** la escritura en `%LOCALAPPDATA%\Danva\assets` puede fallar por permisos; la imagen igual funciona en memoria durante la sesión.
- **El DPI no cambia:** asegúrate de haber seleccionado la imagen y de arrastrar un tirador; la posición y el tamaño se reflejan en el inspector.
- **“U2-Net no está instalado”:** abre ⚙ → Modelos de IA y descarga el modelo, o copia `u2net.onnx` a `%LOCALAPPDATA%\Danva\models`.
- **“El modelo descargado no coincide con el hash esperado”:** la descarga se corrompió o el servidor cambió; borra `%LOCALAPPDATA%\Danva\models\u2net.onnx.part` e inténtalo de nuevo.
- **El primer recorte tarda más:** la primera inferencia carga el modelo (176 MB) y crea la sesión de ONNX Runtime. Las siguientes reutilizan la sesión y son más rápidas.
- **El SVG vectorizado incluye el fondo blanco:** vectoriza el recorte, no la imagen original. Pulsa primero **Quitar fondo**.
- **El SVG se ve algo blando a más de 400 %:** la vista previa se rasteriza a 4× para el lienzo; el archivo SVG guardado sigue siendo vectorial y se puede ampliar sin pérdida.
- **“No se pudo guardar el SVG”:** elige una carpeta con permisos de escritura (Escritorio o Documentos), no una unidad protegida.
- **“Real-ESRGAN no está instalado”:** abre ⚙ → Modelos de IA y descarga el modelo (34 MB).
- **El upscale tarda mucho:** DirectML no está disponible y está usando CPU. Revisa que la GPU y el driver DirectX 12 funcionen; la app cae a CPU automáticamente.
- **“La imagen es demasiado grande para upscale por IA”:** el resultado 4× supera 32 MP. Usa una imagen menor o restaura el original; para logos, vectoriza en lugar de escalar.
- **El upscale no mejora una foto borrosa:** Real-ESRGAN inventa detalle plausible; no recupera información que no existe. Para texto y logos, usa VTracer.
- **Aparecían bordes grises/dentados tipo sticker:** el matte semitransparente del recorte se colaba en VTracer. El vectorizador ahora erosiona el alfa antes de trazar; vuelve a ejecutar el flujo desde el original para regenerar el SVG.
- **El flujo completo se queda en “Paso 2/3”:** U2-Net está procesando el recorte; en imágenes grandes puede tardar. Todavía no hay cancelación.
- **No aparece el botón “Procesar todo”:** faltan U2-Net o Real-ESRGAN, o la imagen supera el límite de 32 MP de salida 4×.
