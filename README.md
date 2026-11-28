# Camel

Translate comics with your own AI provider. Camel detects text, translates dialogue, removes the original lettering, and typesets the result. Review and edit each page in the browser, or use the CLI.

[![Camel workbench showing a translated comic page](assets/workbench.png)](assets/workbench.png)

The sample shows *Invincible* translated into Simplified Chinese. Artwork belongs to its respective rights holders. Click the screenshot to view it at full resolution.

## Features

- **Local image processing.** Analyze comic archives or image folders, detect text, and create masks and layouts in your browser or on the CLI.
- **Your AI provider.** Translate with an OpenAI-compatible API, using your own model, prompt, glossary, and target language. Translation can include page images or use text only.
- **Review and edit.** Correct OCR and dialogue, paint masks, adjust typesetting, and compare the original, erased, and translated pages.
- **Resume and export.** Save progress per page, check terminology and layout, and export a CBZ or PNG pages.

## Get started

1. Open the [workbench](https://sec-ant.github.io/camel/) in a desktop browser. A two-page example project opens on your first visit.
2. In the **Project** menu, choose **Open another project**. Select **Import a comic**, then choose a comic archive, image, or image folder. The comic opens immediately and is saved in browser storage.
3. Choose **Analyze and edit** to detect text and enter the workbench. Camel downloads the default models and font when needed; you can choose your own in advanced setup.
4. In **Settings**, enter your API URL, model, API key, and target language. The API must allow cross-origin browser requests. Use **Jobs** to translate and export.

The workbench interface is available in English, Simplified Chinese, Japanese, French, and Spanish. Choose a language in the title bar; this is separate from the translation target language.

CBZ/ZIP, CBR/RAR, PNG and JPEG are supported; PDF is not currently supported. Browser projects can be downloaded as ZIP files. The default recognition models are:

| File | Model |
| --- | --- |
| `detector.onnx` | [comic-text-and-bubble-detector, detector-v4-s_int8](https://huggingface.co/ogkalu/comic-text-and-bubble-detector) |
| `recognizer.onnx` | [RapidOCR, en_PP-OCRv5_rec_mobile](https://github.com/RapidAI/RapidOCR/blob/main/python/rapidocr/default_models.yaml), including its embedded character dictionary |

New comics are kept in browser storage. Existing project folders can be opened directly in Chromium; Firefox and Safari use a snapshot and provide **Download changes** to save edits. Keep the tab open while jobs run.

## CLI

Install Rust and [just](https://github.com/casey/just), then:

```sh
just install
camel analyze comic.cbz -o book --models /path/to/models
CAMEL_API_KEY=your-key camel translate book --base-url https://example.com/v1 --model your-model
camel export book -o translated.cbz --font /path/to/font.ttf
```

Run `camel --help` or `camel <command> --help` for options, including review, terminology and layout checks. The CLI and workbench share the project format; original images, models, and fonts remain separate.

## Privacy

Image processing runs locally. Translation and model-assisted review send dialogue and, in visual mode, page images to your configured API. Browser settings and the API key stay in browser storage; the key is excluded from project files and exported configuration.

## Develop

You'll need Rust, Node.js 24 or newer, [just](https://github.com/casey/just), `wasm-bindgen-cli` matching `Cargo.toml`, and Binaryen's `wasm-opt`.

```sh
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.129 --locked
just web-dev  # serve at http://localhost:5173
just web      # build the workbench and run frontend tests
just check    # Rust formatting, Clippy, tests, and docs
```

The static build is written to `web/dist/`. Pull requests run Rust and workbench checks in GitHub Actions. Pushes to `main` deploy the workbench to GitHub Pages.

## Architecture

`camel` owns the page model and pixel algorithms. `camel-vision` combines model inference with line segmentation and page recognition. Project workflows in `camel-project/src/workflows/` use the shared scene, rendering and storage engines. The CLI commands and browser workers provide file, network and progress adapters for those workflows.

![Camel workspace dependencies from CLI and WebAssembly down to the project, vision and pixel layers](assets/architecture.svg)

The starter project contains two pages from [*Anda's Game*](https://archive.org/details/CoryDoctorowsFuturisticTalesOfTheHereAndNow), by Cory Doctorow, Dara Naraghi, Esteve Polls and collaborators, with Chinese translations. The sample is licensed for noncommercial use under [CC BY-NC-SA 3.0 US](https://creativecommons.org/licenses/by-nc-sa/3.0/us/); its license is separate from the software. The default preview font is [LXGW WenKai](https://github.com/lxgw/LxgwWenKai), licensed under the SIL Open Font License.
