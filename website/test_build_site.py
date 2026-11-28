"""Publication contract: the progress scoreboard counts and escapes what it publishes."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import build_site

class PublicationTests(unittest.TestCase):
    def test_progress_counts_and_escapes(self):
        sound = dict(measured='2026-11-12', libraries=[
            dict(name='A <b>', passed=2, total=3, misses=['Chord: 2.0 dB quieter around 630 Hz']),
            dict(name='B', passed=3, total=3, misses=[])])
        markup = build_site.render_sound(sound)
        self.assertIn('<strong>5 of 6</strong>', markup)
        self.assertIn('A &lt;b&gt;', markup)
        self.assertEqual(markup.count('<details'), 1)

    def test_sampler_meters_follow_the_board(self):
        rows = [['k.a.1', 'k.a', '', '', 'tested'], ['k.a.2', 'k.a', '', '', 'partial'], ['k.b.1', 'k.b', '', '', 'missing'], ['u.a.1', 'u.a', '', '', 'done']]
        data = dict(ROWS=rows, AREAS=[['k.a', 'A', 'Kontakt'], ['k.b', 'B', 'Kontakt'], ['u.a', 'C', 'UVI']],
                    SUM=[['Kontakt corpus (playable)', [10, 9, 0, 1, 0, 0], False]])
        markup = build_site.render_samplers(data)
        self.assertIn('<strong>33%</strong><span>1 of 3 features done, 1 partly', markup)
        self.assertIn('--a:33.3%;--b:33.3%;--c:66.7%', markup)
        self.assertIn('Plays <b>9 of 10</b>', markup)
        self.assertEqual(markup.count('is-active'), 2)
        self.assertEqual(markup.count('is-next'), len(build_site.NEXT))

    def test_board_data_reads_the_embedded_arrays(self):
        board = '<script>const ROWS=[["a","k.a","g","n","done"]],AREAS=[["k.a","A","Kontakt"]],SUM=[["x",[1],false]];</script>'
        self.assertEqual(build_site.board_data(board)['AREAS'], [['k.a', 'A', 'Kontakt']])


if __name__ == '__main__':
    unittest.main()
