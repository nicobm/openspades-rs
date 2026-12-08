OpenSpades Rust port
====================

This is a Rust port derived from the source code of OpenSpades (the C++
client) and piqueserver (the Python Ace of Spades 0.75 server).

Original OpenSpades: Copyright (c) 2013 yvt and contributors.
Ace of Spades 0.75 / pysnip: Copyright (c) Ben Aksoy, Mathias Kaerlev and
contributors.

OpenSpades is licensed under the GNU General Public License, version 3 or
later, and piqueserver under version 3. This port is derived from both, so the
combined work is distributed under:

    GNU General Public License v3.0 (GPL-3.0)

See LICENSE.md for the full text.

This repository contains no assets from the original game: no maps, textures,
models, sounds or localization catalogs. The world is generated procedurally
by Rust code. Any future assets must be free-culture (for example CC0 or
CC-BY-SA) and compatible with the GPL.

Audio and the OpenSpades license exception
------------------------------------------
OpenSpades' distribution grants an exception for the audio files shipped with
its official releases (they may not be modified or redistributed separately)
and places other contents of its "pak" files that are not in the git
repository into the public domain.

This port uses neither. Every sound is generated at run time by the Rust code
in `src/game/audio` (`osp-audio::synth` and the mixer); no OpenSpades audio
file, pak archive, sample, map, texture or model is copied, modified or
redistributed. The release-audio exception therefore does not apply to this
project, and its synthesized sounds are original works distributed under the
project's GPL-3.0 license.

Server reference
----------------
The Rust server in src/server is a port derived from piqueserver
(https://github.com/piqueserver/piqueserver), Copyright the piqueserver
contributors, licensed GPL-3.0. No Python code is included or executed by
the game.

Because piqueserver is GPL-3.0, the combined port is distributed under
GPL-3.0. Parts derived from OpenSpades remain available under
GPL-3.0-or-later; the combined distribution is GPL-3.0.

ENet reference
--------------
The Rust ENet implementation in src/game/enet reimplements the protocol and
range coder from ENet (https://github.com/lsalzman/enet), Copyright (c)
2002-2024 Lee Salzman and contributors, MIT license. No C code is linked.
