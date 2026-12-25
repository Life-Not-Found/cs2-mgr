# Third-party work

CS2 Manager is MIT licensed (see LICENSE). It contains or downloads work by others:

## In this repository

- **Crosshair share codes** (in crates/daemon/ui/index.html): the format follows [akiver/csgo-sharecode](https://github.com/akiver/csgo-sharecode), whose licence is below.
- **Reading CS2's own files** (crates/daemon/src/s2.rs, viewmodel.rs): the formats follow [ValveResourceFormat](https://github.com/ValveResourceFormat/ValveResourceFormat) (Copyright (c) 2015 ValveResourceFormat Contributors) and [meshoptimizer](https://github.com/zeux/meshoptimizer) (Copyright (c) Arseny Kapoulkine), both under the MIT licence, the same text as below. The weapon and hand models themselves are Valve's: they are read from your own CS2 files and are not part of this project.
- **docs/img/ai-made-*.svg**: from [0rwx.com](https://0rwx.com/), released into the public domain by Namtao Productions.
- **crates/daemon/ui/maps.jpg**: small pictures of Counter-Strike 2 maps, which belong to Valve.

## Downloaded when you use it

- [SteamCMD and the Counter-Strike 2 dedicated server](https://developer.valvesoftware.com/wiki/SteamCMD), from Valve.
- [Metamod:Source](https://www.metamodsource.net/) and [CounterStrikeSharp](https://github.com/roflmuffin/CounterStrikeSharp) (GPL-3.0 with an exception for plugins).
- [SharpTimer](https://github.com/SharpTimer/SharpTimer) (GPL-3.0) and [cs2-tags](https://github.com/CounterStrike2-Plugins-Archive/cs2-tags), for the Surf and KZ timer.
- Map pictures from [MurkyYT/cs2-map-icons](https://github.com/MurkyYT/cs2-map-icons).

## csgo-sharecode

The MIT License (MIT)

Copyright (c) 2017-present AkiVer

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.