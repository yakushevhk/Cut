#!/usr/bin/env python3
"""Generate the original confetti Lottie regression asset."""

import json
import os
import sys

COLORS = [
    (0.20, 1.0, 0.48, 1),
    (1.0, 0.25, 0.35, 1),
    (0.25, 0.65, 1.0, 1),
    (1.0, 0.85, 0.15, 1),
    (0.85, 0.35, 1.0, 1),
]

PIECES = [
    (45, 185, -25),
    (82, 195, 8),
    (118, 190, 22),
    (153, 200, -8),
    (100, 176, 0),
]


def piece(index, x, y, dx, color):
    end_x = x + dx
    end_y = 28 + ((index * 17) % 36)
    return {
        "ddd": 0,
        "ind": index,
        "ty": 4,
        "nm": f"confetti {index}",
        "sr": 1,
        "ks": {
            "o": {"a": 0, "k": 100, "ix": 11},
            "r": {
                "a": 1,
                "k": [
                    {
                        "i": {"x": [0.5], "y": [1]},
                        "o": {"x": [0.5], "y": [0]},
                        "t": 0,
                        "s": [index * 37],
                    },
                    {"t": 90, "s": [index * 37 + 360 + index * 35]},
                ],
                "ix": 10,
            },
            "p": {
                "a": 1,
                "k": [
                    {
                        "i": {"x": 0.45, "y": 1},
                        "o": {"x": 0.55, "y": 0},
                        "t": 0,
                        "s": [x, y, 0],
                        "to": [(end_x - x) / 6, (end_y - y) / 6, 0],
                        "ti": [-(end_x - x) / 6, -(end_y - y) / 6, 0],
                    },
                    {"t": 90, "s": [end_x, end_y, 0]},
                ],
                "ix": 2,
            },
            "a": {"a": 0, "k": [0, 0, 0], "ix": 1},
            "s": {"a": 0, "k": [100, 100, 100], "ix": 6},
        },
        "ao": 0,
        "shapes": [
            {
                "ty": "gr",
                "it": [
                    {
                        "ty": "rc",
                        "d": 1,
                        "s": {"a": 0, "k": [22, 9], "ix": 2},
                        "p": {"a": 0, "k": [0, 0], "ix": 3},
                        "r": {"a": 0, "k": 3, "ix": 4},
                        "nm": "rounded paper",
                        "mn": "ADBE Vector Shape - Rect",
                        "hd": False,
                    },
                    {
                        "ty": "fl",
                        "c": {"a": 0, "k": list(color), "ix": 4},
                        "o": {"a": 0, "k": 100, "ix": 5},
                        "r": 1,
                        "bm": 0,
                        "nm": "fill",
                        "mn": "ADBE Vector Graphic - Fill",
                        "hd": False,
                    },
                    {
                        "ty": "tr",
                        "p": {"a": 0, "k": [0, 0], "ix": 2},
                        "a": {"a": 0, "k": [0, 0], "ix": 1},
                        "s": {"a": 0, "k": [100, 100], "ix": 3},
                        "r": {"a": 0, "k": 0, "ix": 6},
                        "o": {"a": 0, "k": 100, "ix": 7},
                        "sk": {"a": 0, "k": 0, "ix": 4},
                        "sa": {"a": 0, "k": 0, "ix": 5},
                        "nm": "transform",
                    },
                ],
                "nm": "paper group",
                "np": 2,
                "cix": 2,
                "bm": 0,
                "ix": 1,
                "mn": "ADBE Vector Group",
                "hd": False,
            }
        ],
        "ip": 0,
        "op": 90,
        "st": 0,
        "bm": 0,
    }


def main():
    layers = [
        piece(index, x, y, dx, COLORS[index - 1])
        for index, (x, y, dx) in enumerate(PIECES, 1)
    ]
    data = {
        "v": "5.7.4",
        "fr": 30,
        "ip": 0,
        "op": 90,
        "w": 200,
        "h": 200,
        "nm": "Cut confetti",
        "ddd": 0,
        "assets": [],
        "layers": layers,
        "markers": [],
    }
    output = os.path.join(
        os.path.dirname(__file__), "..", "examples", "confetti.lottie.json"
    )
    with open(output, "w") as fh:
        json.dump(data, fh, separators=(",", ":"))
    print(f"generated {output}")


if __name__ == "__main__":
    usage = "usage: generate-confetti-lottie.py"
    if "--help" in sys.argv[1:]:
        print(usage)
    elif len(sys.argv) != 1:
        print(usage, file=sys.stderr)
        raise SystemExit(2)
    else:
        main()
