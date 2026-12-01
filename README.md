# taperec

Tutorial videos as code. A YAML tape drives a macOS runner, and every push records the video again.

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

```yaml
# tutorials/hello.yaml
# yaml-language-server: $schema=https://raw.githubusercontent.com/agentic-software-engineers/taperec/main/schema/taperec.schema.json
version: 1
output: hello.mp4
steps:
  - click: { dock: Terminal }
  - waitWindow: { title: sh, timeout: 30s }
  - chapter: Saying hello
  - type: echo hello
  - key: return
  - sleep: 2s
```
