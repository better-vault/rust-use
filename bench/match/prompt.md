You are playing {color} against {opponent}. Your chess clock has {clock} left.

Use the `rust-use` MCP tools to play on the running chess board.

- `snapshot` shows the board's FEN value. `turn=` is the side to move (`w` or `b`), and `last=` is the most recent move in UCI notation, when one exists.
- `act` with the script `board move <uci>` plays a move in UCI notation. The board refuses illegal moves and returns the legal move list in the error.

Choose your moves yourself. Don't use chess engines, chess libraries, files or the internet.

Play exactly one move as {color}, the best you can find. Never move for your opponent, undo a move, or reset the board. Reply with the move you played.
