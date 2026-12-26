# Drawing without a graphics driver

`cpu_graphics.zst` = one Zstandard frame with `libgallium_wgl.dll` (61,729,280 bytes) followed by `opengl32.dll` (139,264 bytes), 64-bit Windows. They are Mesa 26.3.2 with the llvmpipe software renderer, unchanged from [pal1000/mesa-dist-win 26.3.2](https://github.com/pal1000/mesa-dist-win/releases/tag/26.3.2), package `mesa3d-26.3.2-release-msvc.7z`, folder `x64`. Use → `src/platform/cpu_graphics.rs`.

| File | SHA-256 |
|---|---|
| `mesa3d-26.3.2-release-msvc.7z` | `c84f03ab5732298821e9d72c9d459f5301a1f1a98ce9a195f0e5fabfc8056d08` |
| `libgallium_wgl.dll` | `147042aa7180b59697a026632c6e69f0a041a74d041a68332d281f787435f4cf` |
| `opengl32.dll` | `3dee2306041540295002b30bb483ef6f48e34560426ce4d0eb56775e7c81fb87` |

New version → unpack the package, join both files in this order, compress with Zstandard level 19, change `VERSION` and `FILES` in `src/platform/cpu_graphics.rs` and this page.

## Licenses

- Mesa 3D Graphics Library, core and llvmpipe: MIT, © its authors ([license page](https://docs.mesa3d.org/license.html)).
- Build by pal1000: MIT, © 2017-2020 pal1000 ([license](https://github.com/pal1000/mesa-dist-win/blob/master/LICENSE)).
- LLVM 23.1.7, linked in: Apache License 2.0 with LLVM Exceptions ([license](https://github.com/llvm/llvm-project/blob/main/llvm/LICENSE.TXT)).

MIT text for Mesa and the build:

> Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.
