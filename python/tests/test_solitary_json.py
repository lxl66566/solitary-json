from __future__ import annotations

import json
import math
import sys
import unittest
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))

import solitary_json as sj  # noqa: E402


class SubList(list):
    pass


class SubDict(dict):
    pass


class SubStr(str):
    pass


class SubTuple(tuple):
    pass


class SubInt(int):
    pass


class TestLoads(unittest.TestCase):
    def test_scalars(self) -> None:
        self.assertIsNone(sj.loads("null"))
        self.assertIs(sj.loads("true"), True)
        self.assertIs(sj.loads("false"), False)
        self.assertEqual(sj.loads("0"), 0)
        self.assertEqual(sj.loads("-0"), 0)
        self.assertEqual(sj.loads("42"), 42)
        self.assertEqual(sj.loads("-42"), -42)
        self.assertEqual(sj.loads("1.5"), 1.5)
        self.assertEqual(math.copysign(1.0, sj.loads("-0.0")), -1.0)
        self.assertEqual(sj.loads("1e308"), 1e308)

    def test_wide_integers_stay_exact_python_ints(self) -> None:
        cases = [
            "18446744073709551615",
            "18446744073709551616",
            "-9223372036854775808",
            "-9223372036854775809",
            "1" + "0" * 100,
            "-" + "9" * 400,
        ]
        for text in cases:
            value = sj.loads(text)
            self.assertIs(type(value), int, text)
            self.assertEqual(value, int(text), text)
        self.assertEqual(sj.dumps(sj.loads("1" + "0" * 100)), "1" + "0" * 100)

    def test_strings_and_escapes(self) -> None:
        self.assertEqual(sj.loads('"text"'), "text")
        self.assertEqual(sj.loads(r'"a\"b\\c\/d\b\f\n\r\t"'), 'a"b\\c/d\b\f\n\r\t')
        self.assertEqual(sj.loads(r'"\u0041\u00e9\u4e2d"'), "Aé中")
        self.assertEqual(sj.loads(r'"\ud83d\ude00"'), "😀")
        self.assertEqual(sj.loads('"\\u0000"'), "\x00")
        self.assertEqual(sj.loads('"é中😀"'), "é中😀")
        self.assertEqual(sj.loads('"é中😀"'.encode()), "é中😀")
        self.assertEqual(sj.loads('"é中😀"'.encode("utf-8").decode()), "é中😀")

    def test_containers_and_order(self) -> None:
        value = sj.loads('{"b": 1, "a": [true, null, {"b": 2.5}], "c": {}}')
        self.assertEqual(
            value,
            {"b": 1, "a": [True, None, {"b": 2.5}], "c": {}},
        )
        self.assertEqual(list(value), ["b", "a", "c"])
        self.assertEqual(list(value["a"][2]), ["b"])

    def test_duplicate_keys_keep_first_position_last_value(self) -> None:
        value = sj.loads('{"a": 1, "b": 2, "a": 3}')
        self.assertEqual(value, {"a": 3, "b": 2})
        self.assertEqual(list(value.items()), [("a", 3), ("b", 2)])

    def test_bytes_like_inputs(self) -> None:
        raw = b'{"a": [1, 2]}'
        self.assertEqual(sj.loads(raw), {"a": [1, 2]})
        self.assertEqual(sj.loads(bytearray(raw)), {"a": [1, 2]})
        self.assertEqual(sj.loads(memoryview(raw)), {"a": [1, 2]})

    def test_invalid_utf8(self) -> None:
        with self.assertRaises(sj.JSONDecodeError) as ctx:
            sj.loads(b'"\xff"')
        self.assertIn("invalid UTF-8", str(ctx.exception))
        self.assertIn("char 1", str(ctx.exception))

    def test_strict_rfc8259_rejections(self) -> None:
        bad = [
            "",
            "   ",
            "// comment\n1",
            "/* comment */ 1",
            "[1,]",
            "[1, 2, ]",
            '{"a": 1,}',
            "{a: 1}",
            "{'a': 1}",
            "'abc'",
            "+1",
            "01",
            "-01",
            ".5",
            "1.",
            "1.e2",
            "NaN",
            "Infinity",
            "-Infinity",
            "[1 2]",
            '{"a" 1}',
            '{"a": 1 "b": 2}',
            '"unterminated',
            r'"bad \x escape"',
            r'"lone \ud800 surrogate"',
            "1 2",
            "tru",
            "truex",
            "1e309",
            "1e",
            "-",
        ]
        for text in bad:
            with self.subTest(text=text):
                with self.assertRaises(sj.JSONDecodeError):
                    sj.loads(text)
                self.assertTrue(issubclass(sj.JSONDecodeError, ValueError))

    def test_error_locations(self) -> None:
        cases = {
            "": "unexpected end of input: line 1, column 1 (char 0)",
            "[1,]": "expected value: line 1, column 4 (char 3)",
            '{"a":1,}': "expected string key: line 1, column 8 (char 7)",
            "[1 2]": "expected ',' or ']': line 1, column 4 (char 3)",
            "1 2": "trailing characters: line 1, column 3 (char 2)",
            '{"a":}': "expected value: line 1, column 6 (char 5)",
            "{\n  \"a\": 1,\n  \"b\" 2\n}": "expected ':': line 3, column 7 (char 18)",
        }
        for text, expected in cases.items():
            with self.subTest(text=text):
                with self.assertRaises(sj.JSONDecodeError) as ctx:
                    sj.loads(text)
                self.assertEqual(str(ctx.exception), expected)

    def test_depth_limit(self) -> None:
        ok = "[" * 1024 + "0" + "]" * 1024
        value = sj.loads(ok)
        depth = 0
        while isinstance(value, list):
            value = value[0]
            depth += 1
        self.assertEqual(depth, 1024)
        with self.assertRaises(sj.JSONDecodeError) as ctx:
            sj.loads("[" * 1025 + "0" + "]" * 1025)
        self.assertIn("depth limit exceeded", str(ctx.exception))

    def test_type_errors(self) -> None:
        for bad in [None, 1, 1.5, object()]:
            with self.subTest(bad=bad):
                with self.assertRaises(TypeError):
                    sj.loads(bad)  # type: ignore[arg-type]

    def test_lone_surrogate_input_str(self) -> None:
        with self.assertRaises(UnicodeEncodeError):
            sj.loads('"\ud800"')


class TestDumps(unittest.TestCase):
    def test_scalars(self) -> None:
        self.assertEqual(sj.dumps(None), "null")
        self.assertEqual(sj.dumps(True), "true")
        self.assertEqual(sj.dumps(False), "false")
        self.assertEqual(sj.dumps(0), "0")
        self.assertEqual(sj.dumps(-123), "-123")
        self.assertEqual(sj.dumps(18446744073709551616), "18446744073709551616")
        self.assertEqual(sj.dumps(1.5), "1.5")
        self.assertEqual(sj.dumps(-0.0), "-0.0")
        self.assertEqual(sj.dumps(float("nan")), "null")
        self.assertEqual(sj.dumps(float("inf")), "null")
        self.assertEqual(sj.dumps(float("-inf")), "null")

    def test_strings_escaping_matches_writer(self) -> None:
        value = 'quote" slash\\ newline\n tab\t nul\x00 ctrl\x1f é中😀 /'
        dumped = sj.dumps(value)
        self.assertEqual(json.loads(dumped), value)
        self.assertEqual(
            dumped,
            '"quote\\" slash\\\\ newline\\n tab\\t nul\\u0000 ctrl\\u001f é中😀 /"',
        )

    def test_containers_compact(self) -> None:
        value = {"a": [1, 2.5, True, None, "x"], "b": {}, "c": []}
        self.assertEqual(
            sj.dumps(value),
            '{"a":[1,2.5,true,null,"x"],"b":{},"c":[]}',
        )
        self.assertEqual(sj.dumps((1, 2, "x")), '[1,2,"x"]')

    def test_containers_pretty(self) -> None:
        self.assertEqual(
            sj.dumps_pretty({"a": [1, 2], "b": {}, "c": []}),
            '{\n  "a": [\n    1,\n    2\n  ],\n  "b": {},\n  "c": []\n}',
        )
        self.assertEqual(sj.dumps_pretty([]), "[]")
        self.assertEqual(sj.dumps_pretty({}), "{}")

    def test_subclasses(self) -> None:
        value = SubDict({"a": SubList([SubInt(3), SubStr("x")]), "t": SubTuple([1, 2])})
        self.assertEqual(sj.dumps(value), '{"a":[3,"x"],"t":[1,2]}')

    def test_dict_keys(self) -> None:
        value = {"a": 1, 2: "two", True: "yes", False: "no", None: "nil", 1.5: "f"}
        dumped = sj.dumps(value)
        self.assertEqual(
            json.loads(dumped),
            {"a": 1, "2": "two", "true": "yes", "false": "no", "null": "nil", "1.5": "f"},
        )
        with self.assertRaises(TypeError):
            sj.dumps({(1, 2): "x"})  # type: ignore[dict-item]
        with self.assertRaises(ValueError):
            sj.dumps({float("nan"): "x"})

    def test_unsupported_types(self) -> None:
        for bad in [b"bytes", {1, 2}, object()]:
            with self.subTest(bad=bad):
                with self.assertRaises(TypeError):
                    sj.dumps(bad)

    def test_cycles_and_shared_references(self) -> None:
        shared = [1]
        self.assertEqual(sj.dumps([shared, shared]), "[[1],[1]]")
        cyclic_list: list[object] = []
        cyclic_list.append(cyclic_list)
        with self.assertRaises(ValueError) as ctx:
            sj.dumps(cyclic_list)
        self.assertIn("circular reference", str(ctx.exception))
        cyclic_dict: dict[str, object] = {}
        cyclic_dict["self"] = cyclic_dict
        with self.assertRaises(ValueError):
            sj.dumps(cyclic_dict)

    def test_depth_limit_roundtrip(self) -> None:
        text = "[" * 1024 + "0" + "]" * 1024
        value = sj.loads(text)
        self.assertEqual(sj.dumps(value), text)
        deep: list[object] = []
        node = deep
        for _ in range(5000):
            child: list[object] = []
            node.append(child)
            node = child
        with self.assertRaises(RecursionError):
            sj.dumps(deep)

    def test_dumps_bytes(self) -> None:
        self.assertEqual(sj.dumps_bytes({"a": "é"}), '{"a":"é"}'.encode())

    def test_float_formatting_roundtrip(self) -> None:
        values = [
            0.0,
            -0.0,
            0.1,
            1.2345678901234567,
            1e20,
            1e21,
            1e-6,
            1e-7,
            1e308,
            5e-324,
            300000.0,
        ]
        dumped = sj.dumps(values)
        self.assertEqual(json.loads(dumped), values)
        with self.assertRaises(sj.JSONDecodeError):
            sj.loads("[1e309]")

    def test_error_after_partial_container_is_clean(self) -> None:
        for text in [
            '[1, 2, {"a": [3, 4, bad]}]',
            '{"a": [1, 2, "unterminated',
            '{"a": {"b": {"c": [1, 2, ]}}}',
            '[' + ",".join(["1"] * 1000) + ",]",
        ]:
            with self.subTest(text=text[-30:]):
                with self.assertRaises(sj.JSONDecodeError):
                    sj.loads(text)
        self.assertEqual(sj.loads("[1, 2, 3]"), [1, 2, 3])


class TestCorpora(unittest.TestCase):
    CORPUS_DIR: Path = Path(__file__).resolve().parents[2] / "benches" / "data"

    def test_corpora_roundtrip(self) -> None:
        for name in ["twitter.json", "citm_catalog.json", "canada.json", "mixed.json", "typed.json"]:
            path = self.CORPUS_DIR / name
            if not path.is_file():
                continue
            with self.subTest(corpus=name):
                text = path.read_text()
                expected = json.loads(text)
                parsed = sj.loads(text)
                self.assertEqual(parsed, expected)
                self.assertEqual(sj.loads(text.encode()), expected)
                dumped = sj.dumps(parsed)
                self.assertEqual(json.loads(dumped), expected)
                self.assertEqual(sj.dumps_bytes(parsed).decode(), dumped)


if __name__ == "__main__":
    unittest.main()
