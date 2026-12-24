#!/usr/bin/env python3
"""
Unit Test Suite for Qet4 Website SSG & Build Engine
===================================================
Tests core functionality:
- YAML Frontmatter parser (robustness against colons, lists, specs, type casting)
- Markdown to HTML renderer (code blocks, callouts, tables, lists, blockquotes, heading demotion)
- Template inclusion and cycle detection
- Arabic normalization logic
- Build validation integrity check
"""

import os
import re
import sys
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import build

class TestYamlFrontmatter(unittest.TestCase):
    def test_basic_frontmatter(self):
        raw = """---
title: "فصل تمهيدي"
crate: "kernel_core"
num: "01"
views: 120
---
محتوى المقال هنا.
"""
        data, body = build.parse_yaml_frontmatter(raw)
        self.assertEqual(data.get("title"), "فصل تمهيدي")
        self.assertEqual(data.get("crate"), "kernel_core")
        self.assertEqual(data.get("num"), "01")
        self.assertEqual(data.get("views"), 120)
        self.assertEqual(body.strip(), "محتوى المقال هنا.")

    def test_colon_in_title(self):
        raw = """---
title: "الفصل 04: إدارة الذاكرة الافتراضية (VMM)"
subtitle: "العنوان الفرعي: شرح متقدم"
---
النص.
"""
        data, body = build.parse_yaml_frontmatter(raw)
        self.assertEqual(data.get("title"), "الفصل 04: إدارة الذاكرة الافتراضية (VMM)")
        self.assertEqual(data.get("subtitle"), "العنوان الفرعي: شرح متقدم")

    def test_list_parsing(self):
        raw = """---
title: "فصل التوثيق"
tags:
  - Rust
  - Paging
  - x86_64
---
النص.
"""
        data, _ = build.parse_yaml_frontmatter(raw)
        self.assertEqual(data.get("tags"), ["Rust", "Paging", "x86_64"])

    def test_specs_parsing(self):
        raw = """---
title: "محطة متقدمة"
specs:
  - icon: 🛡️
    label: الأمان
    value: عالي جداً
  - icon: ⚡
    label: الأداء
    value: فائق
---
نص المحطة.
"""
        data, _ = build.parse_yaml_frontmatter(raw)
        self.assertIn("specs", data)
        self.assertEqual(len(data["specs"]), 2)
        self.assertEqual(data["specs"][0]["icon"], "🛡️")
        self.assertEqual(data["specs"][0]["label"], "الأمان")
        self.assertEqual(data["specs"][0]["value"], "عالي جداً")
        self.assertEqual(data["specs"][1]["icon"], "⚡")

    def test_missing_frontmatter(self):
        raw = "مجرد نص عادي بدون أي ترويسة يامل."
        data, body = build.parse_yaml_frontmatter(raw)
        self.assertEqual(data, {})
        self.assertEqual(body, raw)


class TestMarkdownToHtml(unittest.TestCase):
    def test_inline_formatting(self):
        md = "هذا **نص عريض** وهذا *مائل* وهذا `رمز كود` وهذا [رابط](https://qet4.org)."
        html_out = build.markdown_to_html(md)
        self.assertIn("<strong>نص عريض</strong>", html_out)
        self.assertIn("<em>مائل</em>", html_out)
        self.assertIn("<code>رمز كود</code>", html_out)
        self.assertIn('<a href="https://qet4.org">رابط</a>', html_out)

    def test_code_blocks(self):
        md = """```rust:kernel/src/main.rs
pub fn main() {
    println!("Hello Qet4");
}
```"""
        html_out = build.markdown_to_html(md)
        self.assertIn('class="code-box"', html_out)
        self.assertIn('kernel/src/main.rs', html_out)
        self.assertIn('btn-copy-code', html_out)
        self.assertIn('lang-rust', html_out)
        self.assertIn('data-code="pub fn main() {', html_out)
        self.assertIn('<span class="tok-macro">println!</span>', html_out)
        self.assertIn('<span class="tok-str">&quot;Hello Qet4&quot;</span>', html_out)

    def test_callout_blocks(self):
        md = """:::warning تحذير أمني خطير
هذا النص يحتوي على تفاصيل ثغرة أمنية تاريخية.
:::"""
        html_out = build.markdown_to_html(md)
        self.assertIn('callout-box callout-warning', html_out)
        self.assertIn('<div class="callout-title">تحذير أمني خطير</div>', html_out)
        self.assertIn('هذا النص يحتوي على تفاصيل ثغرة أمنية تاريخية.', html_out)

    def test_callout_info(self):
        md = """:::info فلسفة الإثبات الرياضي
اختبار البرامج يظهر وجود الأخطاء لكنه لا يثبت غيابها أبداً!
:::"""
        html_out = build.markdown_to_html(md)
        self.assertIn('callout-box callout-info', html_out)
        self.assertIn('<div class="callout-title">فلسفة الإثبات الرياضي</div>', html_out)

    def test_blockquotes(self):
        md = """> هذا اقتباس عميق من مهندس النواة.
> يمتد على سطرين."""
        html_out = build.markdown_to_html(md)
        self.assertIn('<blockquote class="rich-blockquote">', html_out)
        self.assertIn('هذا اقتباس عميق من مهندس النواة.', html_out)

    def test_tables(self):
        md = """| العمود الأول | العمود الثاني |
| :--- | :--- |
| قيمة 1 | قيمة 2 |
| قيمة 3 | قيمة 4 |"""
        html_out = build.markdown_to_html(md)
        self.assertIn('<table class="rich-table">', html_out)
        self.assertIn('<th>العمود الأول</th>', html_out)
        self.assertIn('<td>قيمة 1</td>', html_out)

    def test_lists(self):
        md = """- عنصر أول
- عنصر ثاني
- عنصر ثالث"""
        html_out = build.markdown_to_html(md)
        self.assertIn('<ul class="rich-list">', html_out)
        self.assertIn('<li>عنصر أول</li>', html_out)

    def test_headings_and_milestone_demotion(self):
        md = "# عنوان رئيسي\n## عنوان فرعي"
        
        # Docs mode: keep h1 as h1
        docs_html = build.markdown_to_html(md, is_milestone=False)
        self.assertIn('class="rich-h1">عنوان رئيسي</h1>', docs_html)
        self.assertIn('class="rich-h2"', docs_html)
        self.assertIn('عنوان فرعي</h2>', docs_html)
        self.assertIn('heading-anchor', docs_html)

        # Milestone mode: demote h1 to h2 to avoid duplicate h1 on page
        milestone_html = build.markdown_to_html(md, is_milestone=True)
        self.assertIn('class="rich-h2"', milestone_html)
        self.assertIn('عنوان رئيسي</h2>', milestone_html)
        self.assertIn('class="rich-h3"', milestone_html)
        self.assertIn('عنوان فرعي</h3>', milestone_html)


class TestTemplateEngine(unittest.TestCase):
    def test_include_resolution(self):
        # Base template includes partials/head.html
        base_layout = os.path.join(build.LAYOUTS_DIR, "base.html")
        with open(base_layout, "r", encoding="utf-8") as f:
            raw_base = f.read()

        resolved_base = build.resolve_template_includes(raw_base)
        self.assertNotIn("<!-- @include", resolved_base)
        self.assertIn("<meta charset=", resolved_base)

        # Doc layout includes partials/theme-switch.html
        doc_layout = os.path.join(build.LAYOUTS_DIR, "doc.html")
        with open(doc_layout, "r", encoding="utf-8") as f:
            raw_doc = f.read()

        resolved_doc = build.resolve_template_includes(raw_doc)
        self.assertNotIn("<!-- @include", resolved_doc)
        self.assertIn("theme-switch-input", resolved_doc)
        self.assertIn("class=\"app-header\"", resolved_doc)

    def test_missing_include_raises(self):
        bad_tpl = "<div><!-- @include non_existent_template_xyz.html --></div>"
        with self.assertRaises(FileNotFoundError):
            build.resolve_template_includes(bad_tpl)


class TestArabicSearchNormalization(unittest.TestCase):
    def normalize_arabic(self, text):
        """Python mirror of normalizeArabic in app.js"""
        if not text:
            return ""
        # 1. إزالة التشكيل
        text = re.sub(r'[\u064B-\u065F\u0670]', '', text)
        # 2. إزالة التطويل
        text = re.sub(r'\u0640', '', text)
        # 3. توحيد الهمزات والألف
        text = re.sub(r'[أإآٱ]', 'ا', text)
        # 4. توحيد التاء المربوطة
        text = re.sub(r'ة', 'ه', text)
        # 5. توحيد الألف المقصورة والياء
        text = re.sub(r'ى', 'ي', text)
        return text.lower().strip()

    def test_normalization(self):
        self.assertEqual(self.normalize_arabic("إدارة"), "اداره")
        self.assertEqual(self.normalize_arabic("أمان"), "امان")
        self.assertEqual(self.normalize_arabic("آلية"), "اليه")
        self.assertEqual(self.normalize_arabic("ذِكْرَى"), "ذكري")
        self.assertEqual(self.normalize_arabic("تَـطْـوِيــلْ"), "تطويل")
        
        # Searching "ذاكرة" should match "ذَاكِرَة"
        norm_query = self.normalize_arabic("ذاكره")
        norm_target = self.normalize_arabic("ذَاكِرَةُ النواة")
        self.assertIn(norm_query, norm_target)


class TestSiteIntegrity(unittest.TestCase):
    def test_validate_build(self):
        """Ensures the built dist/ passes 100% of all structural and link checks"""
        passed = build.validate_build()
        self.assertTrue(passed, "Build validation failed on dist output!")

    def test_single_file_bundle(self):
        """Ensures dist/index.html, dedicated pages, and website/qet4.html are fully bundled and valid"""
        bundle_dist = os.path.join(build.DIST_DIR, "index.html")
        bundle_root = os.path.join(build.BASE_DIR, "qet4.html")
        self.assertTrue(os.path.isfile(bundle_dist), "dist/index.html must exist!")
        self.assertTrue(os.path.isfile(bundle_root), "website/qet4.html must exist!")

        # Clean SPA production files
        fallback_404 = os.path.join(build.BASE_DIR, "404.html")
        redirects_file = os.path.join(build.BASE_DIR, "_redirects")
        vercel_file = os.path.join(build.DIST_DIR, "vercel.json")
        sitemap_file = os.path.join(build.DIST_DIR, "sitemap.xml")
        robots_file = os.path.join(build.DIST_DIR, "robots.txt")
        raw_license_file = os.path.join(build.DIST_DIR, "license")
        headers_file = os.path.join(build.DIST_DIR, "_headers")

        self.assertTrue(os.path.isfile(fallback_404), "website/404.html must exist!")
        self.assertTrue(os.path.isfile(redirects_file), "website/_redirects must exist!")
        self.assertTrue(os.path.isfile(vercel_file), "dist/vercel.json must exist!")
        self.assertTrue(os.path.isfile(sitemap_file), "dist/sitemap.xml must exist!")
        self.assertTrue(os.path.isfile(robots_file), "dist/robots.txt must exist!")
        self.assertTrue(os.path.isfile(raw_license_file), "dist/license must exist!")
        self.assertTrue(os.path.isfile(headers_file), "dist/_headers must exist!")

        # Ensure no redundant 2.5MB duplicate clones exist in dist
        banned_duplicates = ["src.html", "top.html", "docs.html", "milestones.html", "articles.html", "compare.html"]
        for b_file in banned_duplicates:
            p = os.path.join(build.DIST_DIR, b_file)
            self.assertFalse(os.path.exists(p), f"Redundant clone {b_file} should not exist in dist!")

        size_kb = os.path.getsize(bundle_dist) / 1024
        self.assertGreater(size_kb, 500, f"index.html size ({size_kb:.2f} KB) is suspiciously small!")

        with open(bundle_dist, "r", encoding="utf-8") as f:
            content = f.read()

        # SPA views
        self.assertIn('id="view-home"', content)
        self.assertIn('id="view-docs-hub"', content)
        self.assertIn('id="view-doc-single"', content)
        self.assertIn('id="view-milestones"', content)
        self.assertIn('id="view-src"', content)
        self.assertIn('id="view-top"', content)
        self.assertNotIn('id="view-releases"', content)
        self.assertNotIn('btn-trigger-github-modal', content)
        self.assertNotIn('id="githubModal"', content)
        self.assertIn('id="view-articles"', content)
        self.assertIn('id="view-article-single"', content)
        self.assertIn('id="view-compare"', content)

        # Terminology and license assertions
        self.assertIn('رخصة خاصة', content)
        self.assertIn('تعريفات العتاد', content)
        self.assertNotIn('سائقات العتاد', content)
        self.assertNotIn('Dual Licensed: MIT / Apache-2.0', content)

        # Articles and comparison sections
        self.assertIn('home-articles-section', content)
        self.assertIn('compare-table', content)

        # Inlined fonts (Base64)
        self.assertIn('data:font/woff2;base64,', content)
        self.assertIn("'Cairo'", content)
        self.assertIn("'JetBrains Mono'", content)

        # Inlined data & search
        self.assertIn('const CHAPTERS_DATA =', content)
        self.assertIn('const MILESTONES_DATA =', content)
        self.assertIn('const ARTICLES_DATA =', content)
        self.assertIn('const SEARCH_DATA =', content)
        self.assertIn('const ENCRYPTED_KERNEL_PAYLOAD =', content)
        self.assertIn('decryptKernelPayload()', content)
        self.assertIn('let KERNEL_SOURCE_FILES = null;', content)
        self.assertNotIn('vscCopyCode', content)
        self.assertIn('user-select: none !important', content)
        self.assertIn('id="licenseModalGate"', content)
        self.assertIn('id="chkLicenseConsent"', content)
        self.assertIn('id="btnLicenseAgree"', content)
        self.assertIn('id="btnLicenseClose"', content)
        self.assertIn('href="/license"', content)
        self.assertIn('data-route="src"', content)
        self.assertIn('data-route="top"', content)
        self.assertIn('الأمر رقم 80 لسنة 2004', content)
        self.assertIn('function router()', content)
        self.assertIn('function navigateTo(', content)
        self.assertIn('qet4_spa_redirect', content)
        self.assertIn('initVSCodeIDE()', content)
        self.assertIn('initTopTabs()', content)

        # Verify JS syntax in all script tags
        import subprocess
        scripts = re.findall(r'<script\b[^>]*>(.*?)</script>', content, flags=re.DOTALL | re.IGNORECASE)
        for s_idx, s_code in enumerate(scripts):
            if not s_code.strip():
                continue
            res = subprocess.run(
                ["node", "--check"],
                input=s_code,
                text=True,
                capture_output=True
            )
            self.assertEqual(res.returncode, 0, f"Script {s_idx + 1} has syntax error: {res.stderr}")

        # Verify 404.html content
        with open(fallback_404, "r", encoding="utf-8") as f:
            f404_content = f.read()
        self.assertIn('window.location.replace', f404_content)
        self.assertIn('qet4_spa_redirect', f404_content)

        # Verify _redirects content
        with open(redirects_file, "r", encoding="utf-8") as f:
            red_content = f.read()
        self.assertIn('/* /index.html 200', red_content)

        # Verify sitemap.xml includes /license
        sitemap_path = os.path.join(build.DIST_DIR, "sitemap.xml")
        with open(sitemap_path, "r", encoding="utf-8") as f:
            sitemap_content = f.read()
        self.assertIn('https://qet4.com/license', sitemap_content)

        # Verify raw license content and _headers
        with open(raw_license_file, "r", encoding="utf-8") as f:
            lic_content = f.read()
        self.assertIn('ترخيص المصدر المتاح الخاص بنواة كيت4', lic_content)
        self.assertIn('(80) لسنة 2004', lic_content)

        with open(headers_file, "r", encoding="utf-8") as f:
            h_content = f.read()
        self.assertIn('/license', h_content)
        self.assertIn('Content-Type: text/plain; charset=utf-8', h_content)


if __name__ == "__main__":
    unittest.main()
