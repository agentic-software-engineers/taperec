<p align="center">
  <img src="https://raw.githubusercontent.com/agentic-software-engineers/artwork/main/taperec/logo/mark/color.svg" alt="taperec logo" width="170">
</p>

<h1 align="center">taperec</h1>

<p align="center">
  <b>Write the tape. Push the code. Get the video.</b>
</p>

<p align="center">
  <img src=".github/assets/hello.gif" alt="The recorded hello.mp4: Terminal opens from the Dock, a chapter card reads Saying hello, and echo hello runs" width="100%">
</p>

The video as code:

```yaml
# tutorials/hello.yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/agentic-software-engineers/taperec/main/schema/taperec.schema.json
version: 1
output: hello.mp4
steps:
  - click: { dock: Terminal }
  - waitWindow: { title: sh, timeout: 30s }
  - zoom: { point: { x: 480, y: 300 }, scale: 2 }
  - chapter: Saying hello
  - type: echo hello
  - key: return
  - sleep: 2s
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
          dock: Terminal
      - uses: actions/upload-artifact@v7
        with:
          name: tutorials
          path: taperec/
```
