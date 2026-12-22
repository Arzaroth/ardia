import argparse
import pathlib
import sys
import unittest

sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))

import x11_click


class ParsePointTest(unittest.TestCase):
    def test_reads_two_coordinates(self):
        self.assertEqual(x11_click.parse_point('120,-4'), (120, -4))

    def test_refuses_anything_else(self):
        for text in ('120', '1,2,3', 'a,b', '1.5,2'):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                x11_click.parse_point(text)


class ParseButtonTest(unittest.TestCase):
    def test_reads_pointer_buttons(self):
        self.assertEqual([x11_click.parse_button(text) for text in ('1', '3', '5')], [1, 3, 5])

    def test_refuses_anything_else(self):
        for text in ('0', '6', 'left', '-1'):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                x11_click.parse_button(text)


class ParseKeysTest(unittest.TestCase):
    def test_reads_a_chord_with_its_modifiers_first(self):
        self.assertEqual(x11_click.parse_keys('ctrl+t'), ['Control_L', 't'])
        self.assertEqual(x11_click.parse_keys('Escape'), ['Escape'])
        self.assertEqual(x11_click.parse_keys('ctrl+shift+Page_Down'), ['Control_L', 'Shift_L', 'Page_Down'])

    def test_refuses_anything_else(self):
        for text in ('', 'ctrl+', '+t', 'ctrl t', 'ctrl+t;'):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                x11_click.parse_keys(text)


class DescribedFocusTest(unittest.TestCase):
    PARENTS = {0x30: 0x20, 0x20: 0x10, 0x10: 0}
    NAMES = {0x20: 'Settings'}

    def described(self, window):
        return x11_click.described(window, 0x10, self.PARENTS.get, lambda held: self.NAMES.get(held, ''))

    def test_names_the_window_and_its_parents_below_the_root(self):
        self.assertEqual(self.described(0x30), {'kind': 'window', 'windows': [{'id': '0x30', 'name': ''}, {'id': '0x20', 'name': 'Settings'}]})

    def test_the_root_and_pointer_root_send_keys_to_the_window_under_the_pointer(self):
        for window in (0x10, 1):
            self.assertEqual(self.described(window), {'kind': 'pointer', 'windows': []})

    def test_no_focus_is_no_window(self):
        self.assertEqual(self.described(0), {'kind': 'none', 'windows': []})


class ParseWindowTest(unittest.TestCase):
    def test_reads_the_ids_xwininfo_prints(self):
        self.assertEqual(x11_click.parse_window('0x1a00004'), 0x1a00004)

    def test_refuses_anything_that_is_no_window(self):
        for text in ('', '0', '1', 'settings', '-5', '0x100000000'):
            with self.subTest(text=text), self.assertRaises(argparse.ArgumentTypeError):
                x11_click.parse_window(text)


class ArgumentsTest(unittest.TestCase):
    def test_takes_a_point_or_a_chord_but_not_both(self):
        for argv in (['--display', ':9'], ['--display', ':9', '--at', '1,2', '--keys', 'Escape'], ['--display', ':9', '--focus', '--at', '1,2']):
            with self.subTest(argv=argv), self.assertRaises(SystemExit):
                x11_click.main(argv)


if __name__ == '__main__':
    unittest.main()
