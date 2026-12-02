You are playing {color} against {opponent}. Your chess clock has {clock} left.

Use the running chess demo through the `rust-use` CLI.

- `rust-use --app chess snapshot` shows the board's current FEN. `turn=` is the side to move (`w` or `b`), and `last=` is the most recent move in UCI notation, when one exists.
- `rust-use --app chess act "board move <uci>"` plays a move in UCI notation. The board refuses illegal moves and returns the legal move list in the error.

Play exactly one move as {color}, the best you can find. Never move for your opponent, undo a move, or reset the board. Reply with the move you played.
