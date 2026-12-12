<img src="assets/icon.svg" width="64" height="64" alt="">

# Danva

Editor de diseño nativo para Windows, hecho con Rust y [gpui](https://gpui.rs). La meta es crear pósters, publicaciones para redes, franelas, tazas y termos en un mismo espacio de trabajo, con el modelo de documento preparado para impresión profesional.

![Danva en Windows](assets/preview.png)

## Estado actual — Fases 1, 2 e imágenes

La app ya permite trabajar con formas e imágenes:

- Ventana nativa con barra superior, herramientas, capas e inspector.
- Lienzo con zoom, paneo y ajuste automático a la ventana.
- Formatos: A4, póster A2, post 1:1, historia 9:16, franela y taza.
- Herramientas: seleccionar, rectángulo, elipse y mano.
- Creación de formas arrastrando (o con un clic para un tamaño por defecto).
- **Importar imágenes** con el botón, la tecla `I`, arrastrando desde el Explorador o abriendo la app con una ruta.
- **Drag & drop** de archivos sobre cualquier parte de la ventana.
- Imágenes como capas: mover, redimensionar y ordenar.
- **Proporción bloqueada** al arrastrar esquinas de una imagen; `Shift` permite deformar a propósito.
- Inspector de imagen con tamaño nativo, **DPI efectivo** y advertencias de impresión.
- Capas con visibilidad y orden Z.
- Snapping a la página y a otros objetos, con guías rosas.
- Deshacer/rehacer, duplicar y atajos de teclado.
- Guías de impresión: sangrado y área segura, con DPI y medidas físicas en la barra de estado.
- Paleta de color y redondeo de esquinas para rectángulos.
- AssetStore con hash de contenido; el documento solo guarda IDs. Los originales se copian a `%LOCALAPPDATA%\Danva\assets`.
- El modelo ya tiene el campo de máscara preparado para quitar fondos con IA.

Todavía no guarda el documento ni exporta imágenes/PDF. Eso llega en las siguientes fases.

## Requisitos (Windows)

1. Instalar Rust con [rustup](https://rustup.rs). El repo usa el toolchain `stable` y el target `x86_64-pc-windows-msvc`.
2. Instalar **Visual Studio Build Tools 2022** con la carga de trabajo **Desarrollo para el escritorio con C++**. Incluye MSVC y el Windows SDK, que Rust necesita para enlazar.

Comprobar en una terminal nueva:

```powershell
rustc --version
cargo --version
```

## Ejecutar

```powershell
cargo run -p danva
```

También puedes abrir una imagen directamente:

```powershell
cargo run -p danva -- "C:\ruta\a\mi-imagen.png"
```

La primera compilación de gpui tarda unos minutos.

## Controles

| Acción | Atajo |
| --- | --- |
| Importar imagen | `I` |
| Arrastrar imagen | Desde el Explorador a la ventana |
| Seleccionar | `V` |
| Rectángulo | `R` |
| Elipse | `O` |
| Mano / pan | `H` |
| Mover el lienzo | `Espacio` + arrastrar, o botón central |
| Zoom | `Ctrl` + rueda |
| Ajustar a ventana | `Ctrl+0` |
| Tamaño real | `Ctrl+1` |
| Deshacer / rehacer | `Ctrl+Z` / `Ctrl+Shift+Z` |
| Duplicar | `Ctrl+D` |
| Traer al frente / enviar al fondo | `Ctrl+]` / `Ctrl+[` |
| Eliminar | `Supr` o `Retroceso` |
| Mover 1 px / 10 px | Flechas / `Shift` + flechas |
| Cancelar arrastre o selección | `Esc` |

Al dibujar, mantén `Shift` para crear un cuadrado o un círculo.

## Estructura

```
crates/
  danva-core/   Modelo de documento, geometría, presets, historial y snapping
  danva/        App gpui: editor, lienzo, paneles, tema visual y AssetStore
```

El motor está separado de gpui a propósito. La idea es que el mismo documento alimente más adelante la exportación a PNG/PDF y el render de impresión sin duplicar la lógica.

## Pruebas

Guía reproducible con la imagen `test-assets/yoshi.jpg` (735 × 1027): [docs/testing-images.md](docs/testing-images.md).

```powershell
cargo test --workspace
cargo clippy --workspace --all-targets
```

Ahora mismo pasan **29 tests** (22 del motor y 7 de la app).

## Notas de impresión

El documento guarda tamaño en píxeles, DPI, sangrado y área segura. Los presets de imprenta usan 300 DPI y 3 mm de sangrado. La exportación con CMYK/ICC y PDF vectorial es una fase posterior; el modelo ya está preparado para ello.

## IA local (planificada)

La IA será **100% local en inferencia**. Los modelos se descargan opcionalmente desde **Ajustes → Modelos de IA** y, una vez instalados, la app funciona sin internet. La prioridad inicial es **quitar fondo, subir resolución y vectorizar logos**, pensando en pósters, franelas y tazas.

La base de imágenes y assets ya está implementada; la máscara existe como campo del documento. El plan técnico completo está en [docs/ai.md](docs/ai.md).

## Siguientes fases

1. IA local: **Ajustes → Modelos de IA**, quitar fondo y subir resolución.
2. Vectorización de logos a SVG.
3. Texto: tipografía, wrapping y edición en el lienzo.
4. Exportación PNG/JPG/PDF y presets de imprenta.
5. Plantillas, assets y fuentes.
6. Guardado y apertura de documentos.
