<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/agentic-software-engineers/artwork/main/brand/ase/badge/dark.png">
    <img src="https://raw.githubusercontent.com/agentic-software-engineers/artwork/main/brand/ase/badge/light.png" alt="Built by agents, harnessed by Agentic Software Engineers" width="100%">
  </picture>
</p>

<p align="center">
  <img src="https://raw.githubusercontent.com/agentic-software-engineers/artwork/main/projects/taperec/logo/mark/color.svg" alt="Taperec logo" width="170">
</p>

<h1 align="center">Taperec</h1>

<p align="center">
  <b>Describe the steps. Push the code. Get the video.</b>
</p>

<p align="center">
  <a href="https://github.com/agentic-software-engineers/taperec/actions/workflows/check.yaml"><img src="https://github.com/agentic-software-engineers/taperec/actions/workflows/check.yaml/badge.svg?branch=main&event=push" alt="check"></a>
  <a href="https://github.com/agentic-software-engineers/taperec/releases/latest"><img src="https://img.shields.io/github/v/release/agentic-software-engineers/taperec?logo=github&labelColor=24292e" alt="release"></a>
  <a href="https://github.com/agentic-software-engineers/taperec/blob/main/LICENSE"><img src="https://img.shields.io/github/license/agentic-software-engineers/taperec?logo=github&labelColor=24292e" alt="license"></a>
</p>

<p align="center">
  <img src=".github/assets/hello.gif" alt="The recorded hello.mp4: Safari opens full screen, types agentic-software-engineers.com and shows the website" width="100%">
</p>

The video as code:

```yaml
# tutorials/hello.yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/agentic-software-engineers/taperec/main/schema/taperec.schema.json
version: 1
output: hello.mp4
steps:
  - chapter: Visiting the website
  - caption: Open Safari
  - warp:
      length: 1s
      steps:
        - click: { launcher: Safari }
        - focus: Safari
        - sleep: 3s
  - caption: Go full screen
  - key: ctrl+primary+f
  - sleep: 2s
  - zoom: { point: { x: 960, y: 60 }, scale: 2 }
  - caption: Type the address
  - key: primary+l
  - warp:
      length: 2s
      steps:
        - type: agentic-software-engineers.com
  - caption: Open the page
  - key: return
  - warp:
      length: 1s
      steps:
        - waitWindow: { title: Agentic Software Engineers, timeout: 30s }
        - sleep: 1s
  - zoom: off
  - sleep: 2s
  - caption: Enjoy
  - sleep: 16s
```

Put it in your CI/CD, and every change records the video again:

```yaml
# .github/workflows/tutorials.yaml
on: push
jobs:
  tutorials:
    runs-on: macos-26
    steps:
      - uses: actions/checkout@v7
      - uses: agentic-software-engineers/taperec@v0
        with:
          tapes: tutorials/*.yaml
          launchers: Safari
      - uses: actions/upload-artifact@v7
        with:
          name: tutorials
          path: taperec/
```
