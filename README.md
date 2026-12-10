<p align="center">
  <img src="https://raw.githubusercontent.com/agentic-software-engineers/artwork/main/taperec/logo/mark/color.svg" alt="taperec logo" width="170">
</p>

<h1 align="center">taperec</h1>

<p align="center">
  <b>Write the tape. Push the code. Get the video.</b>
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
bar: { at: bottom }
steps:
  - chapter: Visiting the website
  - warp:
      label: Opening Safari
      length: 1s
      steps:
        - click: { dock: Safari }
        - focus: Safari
        - sleep: 3s
  - key: ctrl+primary+f
  - sleep: 2s
  - zoom: { point: { x: 960, y: 60 }, scale: 2 }
  - key: primary+l
  - warp:
      label: Typing the address
      length: 2s
      steps:
        - type: agentic-software-engineers.com
  - key: return
  - warp:
      label: Loading the website
      length: 1s
      steps:
        - waitWindow: { title: Agentic Software Engineers, timeout: 30s }
        - sleep: 1s
  - zoom: off
  - sleep: 18s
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
          dock: Safari
      - uses: actions/upload-artifact@v7
        with:
          name: tutorials
          path: taperec/
```
