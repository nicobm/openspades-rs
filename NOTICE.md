OpenSpades Rust port
====================

This is a Rust port derived from the source code of OpenSpades (the C++
client) and piqueserver (the Python Ace of Spades 0.75 server).

Original OpenSpades: Copyright (c) 2013 yvt and contributors.
Ace of Spades 0.75 / pysnip: Copyright (c) Ben Aksoy, Mathias Kaerlev and
contributors.

OpenSpades is licensed under the GNU General Public License, version 3 or
later. A port or translation of GPL-covered source code is a derivative work,
so this port is distributed under the same license:

    GNU General Public License v3.0 or later (GPL-3.0-or-later)

See LICENSE.md for the full text.

This repository contains no assets from the original game: no maps, textures,
models, sounds or localization catalogs. The world is generated procedurally
by Rust code. Any future assets must be free-culture (for example CC0 or
CC-BY-SA) and compatible with the GPL.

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
The Rust ENet implementation in src/crates/enet reimplements the protocol and
range coder from ENet (https://github.com/lsalzman/enet), Copyright (c)
2002-2024 Lee Salzman and contributors, MIT license. No C code is linked.
