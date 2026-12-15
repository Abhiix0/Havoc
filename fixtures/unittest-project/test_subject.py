import unittest

from subject import eligible


class EligibilityTests(unittest.TestCase):
    def test_boundary(self):
        self.assertTrue(eligible(10))
