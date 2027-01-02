import unittest
from example import BOUNDARY
from subject import eligible

class TestBoundary(unittest.TestCase):
    def test_boundary(self):
        self.assertTrue(eligible(BOUNDARY))
