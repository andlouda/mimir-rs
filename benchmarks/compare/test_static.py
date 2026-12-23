"""Small, synthetic checks for the metrics. These never import either app."""
import unittest
from static import analyze, category, distribution


class StaticMetrics(unittest.TestCase):
    def test_rust_inline_test_module_does_not_hide_later_product_code(self):
        src = b"""fn first() {}
#[cfg(test)]
mod tests {
    #[test] fn check() {}
}
fn last() { if true {} }
"""
        app, tests, functions = analyze("src/lib.rs", src, "rust", False)
        self.assertEqual((app, tests), (2, 4))
        self.assertEqual([f["name"] for f in functions], ["first", "last"])
        self.assertEqual(functions[1]["decisions"], 1)

    def test_test_and_product_paths(self):
        self.assertEqual(category("crates/ui/src/connection_test.rs"), ("rust", False))
        self.assertEqual(category("crates/core/src/secrets_tests.rs"), ("rust", True))
        self.assertEqual(category("app/ssh/x_test.go"), ("go", True))
        self.assertEqual(category("app/ai_test_connection.go"), ("go", False))
        self.assertEqual(category("app/frontend/src/lib/x.test.js"), ("web", True))
        self.assertIsNone(category("app/frontend/wailsjs/go/main/App.js"))
        self.assertIsNone(category("app/frontend/src/lib/locales/en.js"))

    def test_go_cases_and_loop(self):
        src = b"""package demo
func run(i int) {
    for i > 0 { switch i { case 1: return; default: i-- } }
}
"""
        _, _, functions = analyze("app/demo.go", src, "go", False)
        self.assertEqual(functions[0]["decisions"], 3)
        self.assertEqual(functions[0]["lines"], 3)

    def test_svelte_scripts_keep_original_lines(self):
        src = b"""<script context="module">
const one = () => true;
</script>
<script>
function two() { return one() ? 1 : 0; }
</script>
<div>ok</div>
"""
        app, _, functions = analyze("app/frontend/src/A.svelte", src, "web", False)
        self.assertEqual(app, 7)
        self.assertEqual([(f["name"], f["line"]) for f in functions], [("one", 2), ("two", 5)])
        self.assertEqual(functions[1]["decisions"], 1)

    def test_nearest_rank(self):
        self.assertEqual(distribution(range(1, 21)), {"p50": 10, "p95": 19, "p100": 20})


if __name__ == "__main__":
    unittest.main()
