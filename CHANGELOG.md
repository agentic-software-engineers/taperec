# Changelog

## 0.1.0 (2026-12-15)


### ⚠ BREAKING CHANGES

* **desktop:** drive macOS through its own frameworks in Rust ([#156](https://github.com/agentic-software-engineers/taperec/issues/156))
* **desktop:** pick the OS in one place and name launchers ([#143](https://github.com/agentic-software-engineers/taperec/issues/143))
* **warp:** explain each step in focus and squeeze still stretches ([#140](https://github.com/agentic-software-engineers/taperec/issues/140))

### Features

* **action:** choose the desktop wallpaper, a color or an image ([#30](https://github.com/agentic-software-engineers/taperec/issues/30)) ([f482566](https://github.com/agentic-software-engineers/taperec/commit/f4825664c9ab3ff207c82133915f823eaa622c16))
* **action:** default the wallpaper to macOS's desktop picture ([297ad97](https://github.com/agentic-software-engineers/taperec/commit/297ad9731f83d0430293804f3a86bea2cf221f3d))
* **action:** record on Intel Macs ([#5](https://github.com/agentic-software-engineers/taperec/issues/5)) ([5591cf7](https://github.com/agentic-software-engineers/taperec/commit/5591cf76fa75db7b94bd72983718e6864dbb9ba8))
* **capture:** record with ffmpeg or ScreenCaptureKit, chosen per Mac ([#20](https://github.com/agentic-software-engineers/taperec/issues/20)) ([3c66e27](https://github.com/agentic-software-engineers/taperec/commit/3c66e274fe2a358c3f9ed8089cb5a4599a7a0aa7))
* **desktop:** drive macOS through a typed Swift helper ([#18](https://github.com/agentic-software-engineers/taperec/issues/18)) ([17bdeb1](https://github.com/agentic-software-engineers/taperec/commit/17bdeb18bceef9921294af17c5c9064f3206bbe8))
* **desktop:** drive macOS through its own frameworks in Rust ([#156](https://github.com/agentic-software-engineers/taperec/issues/156)) ([8cf7349](https://github.com/agentic-software-engineers/taperec/commit/8cf734995239f69373c5fbaf8865bf98487ca83f))
* **repo:** record macOS tutorial videos from tape files ([f61a07d](https://github.com/agentic-software-engineers/taperec/commit/f61a07d61d4fba81473e55bb326fb17c231800f7))
* **tape:** click buttons by label, focus apps and paste text ([#11](https://github.com/agentic-software-engineers/taperec/issues/11)) ([d2e0248](https://github.com/agentic-software-engineers/taperec/commit/d2e0248e435d8d3b50e07b58b04bb57d052fb60b))
* **tape:** end a waitUntil early when its failWhen check succeeds ([#25](https://github.com/agentic-software-engineers/taperec/issues/25)) ([169a4c1](https://github.com/agentic-software-engineers/taperec/commit/169a4c1788c1a972af1a5766b307fd3741e1bab7))
* **tape:** let a tape place the bar ([#123](https://github.com/agentic-software-engineers/taperec/issues/123)) ([1935b8a](https://github.com/agentic-software-engineers/taperec/commit/1935b8a56f7a2112bf86cf6bf6a95ae74bd4a077))
* **tape:** place after effects against marks in an edit file ([#40](https://github.com/agentic-software-engineers/taperec/issues/40)) ([bfa71b1](https://github.com/agentic-software-engineers/taperec/commit/bfa71b11c07f9d169057eb5173e5affc0ae7ea09))
* **tape:** state the format version in tapes, edit files and timelines ([#72](https://github.com/agentic-software-engineers/taperec/issues/72)) ([b05e9d2](https://github.com/agentic-software-engineers/taperec/commit/b05e9d2f7939c00d9050723c0b35614607ed81ca))
* **tape:** write tapes in YAML with a JSON Schema ([#14](https://github.com/agentic-software-engineers/taperec/issues/14)) ([4040e24](https://github.com/agentic-software-engineers/taperec/commit/4040e24240865502c8ad46935b531f2dad0f9938))
* **warp:** announce overlays in the centre and settle them ([#43](https://github.com/agentic-software-engineers/taperec/issues/43)) ([dbb28b6](https://github.com/agentic-software-engineers/taperec/commit/dbb28b6e7daaf65bad51b0cf69766cbccb6c4e54))
* **warp:** draw overlays in Rust so render runs on any machine ([#41](https://github.com/agentic-software-engineers/taperec/issues/41)) ([3023b9c](https://github.com/agentic-software-engineers/taperec/commit/3023b9c038b72d42ba73966578ce8f5c6f334506))
* **warp:** explain each step in focus and squeeze still stretches ([#140](https://github.com/agentic-software-engineers/taperec/issues/140)) ([617b791](https://github.com/agentic-software-engineers/taperec/commit/617b791edc161eff949c4634f5f0a40898000bdb))
* **warp:** keep the raw recording and render it in a second stage ([#15](https://github.com/agentic-software-engineers/taperec/issues/15)) ([1a20e30](https://github.com/agentic-software-engineers/taperec/commit/1a20e30e2a9ccf10d7c512388680f68ce2935b74))
* **warp:** show chapters, comments, effects and keys in one frosted bar ([#47](https://github.com/agentic-software-engineers/taperec/issues/47)) ([82d433b](https://github.com/agentic-software-engineers/taperec/commit/82d433b4970ab636b9c7f0df2a24c2af155784d0))
* **warp:** show every after effect in the bar ([#42](https://github.com/agentic-software-engineers/taperec/issues/42)) ([26a2c39](https://github.com/agentic-software-engineers/taperec/commit/26a2c39c28ec8057f31854017822dd843e536aba))
* **warp:** show tape-chosen text in a bar along the top of the video ([#34](https://github.com/agentic-software-engineers/taperec/issues/34)) ([f62d199](https://github.com/agentic-software-engineers/taperec/commit/f62d199f3aacf288d0df711d23d4258f5e39a51a))
* **warp:** zoom onto the window under a mark ([#45](https://github.com/agentic-software-engineers/taperec/issues/45)) ([852c646](https://github.com/agentic-software-engineers/taperec/commit/852c64615a42823e32f868379243b98de2204663))
* **warp:** zoom the video onto a target the tape chooses ([#36](https://github.com/agentic-software-engineers/taperec/issues/36)) ([c97a4cf](https://github.com/agentic-software-engineers/taperec/commit/c97a4cff149955d0ee58a7eaffe7252c024eaf76))


### Bug Fixes

* **action:** draw Safari's pages on hosted Macs ([#121](https://github.com/agentic-software-engineers/taperec/issues/121)) ([e269f50](https://github.com/agentic-software-engineers/taperec/commit/e269f5024c0ce77c05ea5f948dde5f5377920773))
* **action:** give Intel recordings real icons ([#46](https://github.com/agentic-software-engineers/taperec/issues/46)) ([412caf6](https://github.com/agentic-software-engineers/taperec/commit/412caf69107f6efee1fd7d2463773fb953d812d6))
* **action:** install a static ffmpeg on Intel runners ([#135](https://github.com/agentic-software-engineers/taperec/issues/135)) ([96091de](https://github.com/agentic-software-engineers/taperec/commit/96091de2952875be345979f27ea805f866b6e564))
* **action:** keep a click on the wallpaper from hiding windows ([#12](https://github.com/agentic-software-engineers/taperec/issues/12)) ([5050340](https://github.com/agentic-software-engineers/taperec/commit/505034024bd9a6c3e8ff9fb554c5743aea0ca045))
* **action:** keep the Intel desktop responsive ([#8](https://github.com/agentic-software-engineers/taperec/issues/8)) ([187d274](https://github.com/agentic-software-engineers/taperec/commit/187d274b2d536c7016ab2b6167d80339527672a4))
* **action:** keep the pinned Intel ffmpeg between runs ([#145](https://github.com/agentic-software-engineers/taperec/issues/145)) ([4bfca5c](https://github.com/agentic-software-engineers/taperec/commit/4bfca5c179b62f150ceaba27fc6a3f6e1ebcc62b))
* **action:** put the tools on the path of the job's later steps ([#141](https://github.com/agentic-software-engineers/taperec/issues/141)) ([b6846f7](https://github.com/agentic-software-engineers/taperec/commit/b6846f7b2eca5153ab7fcd6fecf198d36b7f7d6f))
* **action:** record a Mac with motion and plain Safari suggestions ([#122](https://github.com/agentic-software-engineers/taperec/issues/122)) ([dc4157f](https://github.com/agentic-software-engineers/taperec/commit/dc4157f3de07404fb466da64779124db7baa5b18))
* **deps:** update font crates (minor) ([#75](https://github.com/agentic-software-engineers/taperec/issues/75)) ([7ef814e](https://github.com/agentic-software-engineers/taperec/commit/7ef814e12f56496450edf016e07ddf60b11a8607))
* **deps:** update rust crate serde_json to v1.0.157 [security] ([#115](https://github.com/agentic-software-engineers/taperec/issues/115)) ([f98c163](https://github.com/agentic-software-engineers/taperec/commit/f98c1636bbb34ba338b048bfe065f7e0efeee0a2))
* **desktop:** deliver every typed character ([#9](https://github.com/agentic-software-engineers/taperec/issues/9)) ([217baef](https://github.com/agentic-software-engineers/taperec/commit/217baefa945b34a0308b0e3ba4460b92c4f0912c))
* **desktop:** deliver lone key presses ([#7](https://github.com/agentic-software-engineers/taperec/issues/7)) ([ff0b5ac](https://github.com/agentic-software-engineers/taperec/commit/ff0b5acc29589b6bf67ebe26308f5828e2b3502d))
* **desktop:** give every desktop action a time limit ([#112](https://github.com/agentic-software-engineers/taperec/issues/112)) ([ee83a80](https://github.com/agentic-software-engineers/taperec/commit/ee83a80811062559b4c91d16d84783a9ec95067f))
* **desktop:** keep pointer glides on time when moves are slow ([#23](https://github.com/agentic-software-engineers/taperec/issues/23)) ([eb214fd](https://github.com/agentic-software-engineers/taperec/commit/eb214fdf6ac4cc5cbca68acdaf405c97e9848228))
* **warp:** keep the overlays in time when one rounds to nothing ([#108](https://github.com/agentic-software-engineers/taperec/issues/108)) ([e9bc187](https://github.com/agentic-software-engineers/taperec/commit/e9bc1873c7e06066b2d905f113909a041d6d2591))
* **warp:** save the timeline first and draw overlays when rendering ([#38](https://github.com/agentic-software-engineers/taperec/issues/38)) ([b33654b](https://github.com/agentic-software-engineers/taperec/commit/b33654b374779d501154d0e6a0eb93cf49fba233))


### Performance Improvements

* **action:** cache Homebrew downloads and the source build ([#6](https://github.com/agentic-software-engineers/taperec/issues/6)) ([f527ae9](https://github.com/agentic-software-engineers/taperec/commit/f527ae96d3a1befa4b1760db638a44e82124be57))
* **desktop:** type each text in one helper call ([#127](https://github.com/agentic-software-engineers/taperec/issues/127)) ([e36766f](https://github.com/agentic-software-engineers/taperec/commit/e36766f84d81a1ad1f94d018a01f7442c5c9c144))


### Code Refactoring

* **desktop:** pick the OS in one place and name launchers ([#143](https://github.com/agentic-software-engineers/taperec/issues/143)) ([4118ab9](https://github.com/agentic-software-engineers/taperec/commit/4118ab9a8de77bfd62314645479bb1992ef11da4))
