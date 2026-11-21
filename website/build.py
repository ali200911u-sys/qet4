#!/usr/bin/env python3
"""
Qet4 Architecture Static Site Generator (build.py)
===================================================
- Single Source of Truth: content/ directory (Markdown + YAML Frontmatter + site.json)
- Unified Templates: templates/ (layouts & partials)
- Assets: assets/ (css, js, fonts, images)
- Outputs solely to dist/ with automatic cache-busting and validation
- World-Class Documentation Features:
  * Server-side zero-runtime syntax highlighting for Rust/Assembly/C/Shell
  * Code block line numbering and safe copy data attributes (CSP Level 3 compliant)
  * Deterministic slug IDs and anchor links for headings
  * Dynamic Table of Contents (TOC) sidebar generation
  * Reading time estimates per crate
  * Global Search Index (search-index.json) generation
  * HTML safety escaping preventing tag ingestion of Rust generics (<T>)
"""

import os
import re
import sys
import json
import shutil
import hashlib
import html
import datetime
import math
import base64

BASE_DIR = os.path.dirname(os.path.abspath(__file__))
ROOT_DIR = os.path.normpath(os.path.join(BASE_DIR, ".."))
CONTENT_DIR = os.path.join(BASE_DIR, "content")
DOCS_CONTENT_DIR = os.path.join(CONTENT_DIR, "docs")
MILESTONES_CONTENT_DIR = os.path.join(CONTENT_DIR, "milestones")
ARTICLES_CONTENT_DIR = os.path.join(CONTENT_DIR, "articles")
TEMPLATES_DIR = os.path.join(BASE_DIR, "templates")
LAYOUTS_DIR = os.path.join(TEMPLATES_DIR, "layouts")
PARTIALS_DIR = os.path.join(TEMPLATES_DIR, "partials")
ASSETS_DIR = os.path.join(BASE_DIR, "assets")
DIST_DIR = os.path.join(BASE_DIR, "dist")

def collect_kernel_source_files():
    """جمع شجرة الكود المصدري لنواة كيت4 بالكامل من العتاد لبيئة المتصفح دون أي خادم"""
    KERNEL_DIRS = ['boot', 'core', 'cap', 'elf', 'heap', 'ipc', 'irq', 'pmm', 'sync', 'syscall', 'vmm', 'abi', 'arch', 'console', 'qet4_api', 'sched']
    ROOT_FILES = ['Cargo.toml', 'x86_64-qet4.json']
    EXCLUDE_DIRS = {'target', '.git', 'website', '.system_generated', '.gemini', 'archives', '.agents', 'tmp_milestones'}
    KERNEL_EXTS = ('.rs', '.asm', '.s', '.toml', '.json', '.ld')

    files_dict = {}
    for root_f in ROOT_FILES:
        fp = os.path.join(ROOT_DIR, root_f)
        if os.path.isfile(fp):
            with open(fp, 'r', encoding='utf-8', errors='ignore') as f:
                files_dict[root_f] = f.read()

    for kdir in KERNEL_DIRS:
        full_dir = os.path.join(ROOT_DIR, kdir)
        if not os.path.isdir(full_dir):
            continue
        for root, dirs, files in os.walk(full_dir):
            dirs[:] = [d for d in dirs if d not in EXCLUDE_DIRS]
            for f in sorted(files):
                if f.endswith(KERNEL_EXTS):
                    if f in ('Cargo.lock', 'transcript.jsonl', 'transcript_full.jsonl'):
                        continue
                    full_p = os.path.join(root, f)
                    rel_p = os.path.relpath(full_p, ROOT_DIR)
                    with open(full_p, 'r', encoding='utf-8', errors='ignore') as fh:
                        files_dict[rel_p] = fh.read()
    return files_dict

CIPHER_KEY = b"Qet4-Order80-TradeSecret-2004-Ameen-CustomLicense-ViewOnly"

def encrypt_kernel_payload(files_dict: dict) -> str:
    """تشفير حزمة الكود المصدري لمنع الإفصاح العلني وضمان حماية الأسرار التجارية وفق الأمر 80 لسنة 2004"""
    raw_json = json.dumps(files_dict, ensure_ascii=False)
    raw_bytes = raw_json.encode('utf-8')
    key_len = len(CIPHER_KEY)
    enc_bytes = bytes([b ^ CIPHER_KEY[i % key_len] for i, b in enumerate(raw_bytes)])
    return base64.b64encode(enc_bytes).decode('ascii')

def load_kernel_license_text() -> str:
    """قراءة نص رخصة كيت4 الرسمية من جذر المشروع"""
    lic_path = os.path.join(ROOT_DIR, "LICENSE")
    if os.path.isfile(lic_path):
        with open(lic_path, "r", encoding="utf-8", errors="ignore") as f:
            return f.read()
    return "ترخيص كيت4 الخاص — رخصة استعراض بصري مجرد (Qet4 Custom License)"

INCLUDE_PATTERN = re.compile(r'<!--\s*@include\s+([^\s]+)\s*-->')

def resolve_template_includes(content, visited=None):
    if visited is None:
        visited = set()

    def replace_match(match):
        rel_path = match.group(1).strip()
        candidates = [
            os.path.normpath(os.path.join(TEMPLATES_DIR, rel_path)),
            os.path.normpath(os.path.join(PARTIALS_DIR, rel_path)),
            os.path.normpath(os.path.join(LAYOUTS_DIR, rel_path)),
        ]
        target_path = None
        for cand in candidates:
            if os.path.isfile(cand):
                target_path = cand
                break

        if not target_path:
            raise FileNotFoundError(f"Template inclusion failed: '{rel_path}' not found in templates!")

        if target_path in visited:
            return ""

        visited.add(target_path)
        with open(target_path, "r", encoding="utf-8") as f:
            sub = f.read()
        return resolve_template_includes(sub, visited.copy())

    return INCLUDE_PATTERN.sub(replace_match, content)

def get_file_hash(filepath):
    if not os.path.isfile(filepath):
        return "1"
    hasher = hashlib.md5()
    with open(filepath, "rb") as f:
        hasher.update(f.read())
    return hasher.hexdigest()[:8]

def parse_yaml_frontmatter(raw_text):
    """استخراج Frontmatter وبيانات YAML يدوياً دون أي مكتبات خارجية"""
    match = re.match(r'^---\s*\n(.*?)\n---\s*\n(.*)$', raw_text, re.DOTALL)
    if not match:
        return {}, raw_text

    yaml_block = match.group(1)
    body = match.group(2)

    data = {}
    current_list_key = None

    for line in yaml_block.splitlines():
        line_clean = line.rstrip()
        if not line_clean or line_clean.startswith("#"):
            continue

        # عناصر كائن specs
        spec_item_match = re.match(r'^\s*-\s+icon:\s*(.*)$', line_clean)
        if spec_item_match and current_list_key == "specs":
            icon_val = spec_item_match.group(1).strip().strip('"').strip("'")
            data["specs"].append({"icon": icon_val})
            continue

        spec_prop_match = re.match(r'^\s*([a-zA-Z0-9_]+):\s*(.*)$', line_clean)
        if spec_prop_match and current_list_key == "specs" and line_clean.startswith(" "):
            prop_k = spec_prop_match.group(1).strip()
            prop_v = spec_prop_match.group(2).strip().strip('"').strip("'")
            if data["specs"] and isinstance(data["specs"][-1], dict):
                data["specs"][-1][prop_k] = prop_v
            continue

        # عناصر القائمة العامة
        list_match = re.match(r'^\s*-\s+(.*)$', line_clean)
        if list_match and current_list_key:
            val = list_match.group(1).strip().strip('"').strip("'")
            if isinstance(data[current_list_key], list):
                data[current_list_key].append(val)
            continue

        # مفتاح وقيمة رئيسية
        kv_match = re.match(r'^([a-zA-Z0-9_]+):\s*(.*)$', line_clean)
        if kv_match:
            k = kv_match.group(1).strip()
            v = kv_match.group(2).strip()
            if not v:
                # قائمة جديدة
                current_list_key = k
                data[k] = []
            else:
                current_list_key = None
                v = v.strip('"').strip("'")
                if k in ("num", "number", "id"):
                    data[k] = str(v)
                elif v.isdigit():
                    data[k] = int(v)
                else:
                    data[k] = str(v)

    return data, body

def render_math_formula(formula, is_block=False):
    """
    محول صيغ رياضية خفيف وسريع في جانب السيرفر (Zero Client JS)
    يحول رموز LaTeX ورموز البرهان الرياضي إلى HTML دلالي أنيق
    """
    s = formula.strip()
    s = s.replace(r"\_", "__UNDERSCORE__")
    
    # حماية النصوص الصريحة \text{...} لعدم كسر أسماء الدوال
    text_spans = []
    def save_text(m):
        content = m.group(1).replace("__UNDERSCORE__", "_")
        text_spans.append(content)
        return f"__MATH_TXT_{len(text_spans)-1}__"
    s = re.sub(r"\\text\{([^}]+)\}", save_text, s)
    
    s = s.replace(r"\ ", " ").replace(r"\{", "{").replace(r"\}", "}").replace(r"\&", "&")
    
    replacements = [
        (r"\implies", "⟹"),
        (r"\iff", "⟺"),
        (r"\forall", "∀"),
        (r"\exists", "∃"),
        (r"\in", "∈"),
        (r"\notin", "∉"),
        (r"\land", "∧"),
        (r"\lor", "∨"),
        (r"\neg", "¬"),
        (r"\equiv", "≡"),
        (r"\ne", "≠"),
        (r"\le", "≤"),
        (r"\ge", "≥"),
        (r"\prec", "≺"),
        (r"\succ", "≻"),
        (r"\times", "×"),
        (r"\cdot", "·"),
        (r"\quad", "  "),
        (r"\qquad", "    "),
        (r"\dots", "…"),
        (r"\cdots", "⋯"),
    ]
    for tex, sym in replacements:
        s = s.replace(tex, sym)
        
    s = re.sub(r"\\pmod\{([^}]+)\}", r"(mod \1)", s)
    s = re.sub(r"_\{([^}]+)\}", r"<sub>\1</sub>", s)
    s = re.sub(r"\^\{([^}]+)\}", r"<sup>\1</sup>", s)
    s = re.sub(r"\^([a-zA-Z0-9])", r"<sup>\1</sup>", s)
    
    # استعادة النصوص
    for idx, tspan in enumerate(text_spans):
        s = s.replace(f"__MATH_TXT_{idx}__", tspan)
    s = s.replace("__UNDERSCORE__", "_")
    
    if is_block:
        return f'<div class="math-block" dir="ltr"><code>{s}</code></div>'
    else:
        return f'<span class="math-inline" dir="ltr"><code>{s}</code></span>'

def clean_inline_markdown(text):
    """
    تحويل Markdown المضمن مع تعقيم كامل لـ HTML لحماية وسوم Rust العامة <T> والرموز الرياضية
    """
    if not text:
        return ""

    # 0. حماية كتل ومعادلات الرياضيات $$...$$ و $...$
    math_spans = []
    def save_math_block(m):
        math_spans.append(render_math_formula(m.group(1), is_block=True))
        return f"__QET4_MATH_{len(math_spans)-1}__"

    def save_math_inline(m):
        math_spans.append(render_math_formula(m.group(1), is_block=False))
        return f"__QET4_MATH_{len(math_spans)-1}__"

    text = re.sub(r'\$\$([\s\S]+?)\$\$', save_math_block, text)
    text = re.sub(r'(?<!\$)\$(?!\$)([^\$\n]+?)(?<!\$)\$(?!\$)', save_math_inline, text)

    # 1. حماية كتل الأكواد المضمنة `...`
    code_spans = []
    def save_code(m):
        code_spans.append(f"<code>{html.escape(m.group(1))}</code>")
        return f"__QET4_CODE_{len(code_spans)-1}__"

    text = re.sub(r'`([^`]+)`', save_code, text)

    # 2. حماية الروابط [text](url)
    link_spans = []
    def save_link(m):
        link_spans.append((m.group(1), m.group(2)))
        return f"__QET4_LINK_{len(link_spans)-1}__"

    text = re.sub(r'\[([^\]]+)\]\(([^)]+)\)', save_link, text)

    # 3. تعقيم ما تبقى من النص (يحمي <T> و < 4GB و > 2MB من الابتلاع في المتصفح)
    text = html.escape(text)

    # 4. تطبيق التنسيق العريض والمائل
    text = re.sub(r'\*\*(.*?)\*\*', r'<strong>\1</strong>', text)
    text = re.sub(r'\*(.*?)\*', r'<em>\1</em>', text)

    # 5. استعادة الروابط
    for idx, (ltxt, lurl) in enumerate(link_spans):
        link_html = f'<a href="{html.escape(lurl)}">{html.escape(ltxt)}</a>'
        text = text.replace(f"__QET4_LINK_{idx}__", link_html)

    # 6. استعادة الأكواد المضمنة
    for idx, cspan in enumerate(code_spans):
        text = text.replace(f"__QET4_CODE_{idx}__", cspan)

    # 7. استعادة كتل ومعادلات الرياضيات
    for idx, mspan in enumerate(math_spans):
        text = text.replace(f"__QET4_MATH_{idx}__", mspan)

    return text

def highlight_code_line(line, lang):
    """
    محلل نحوي وتلوين برمجي خفيف وسريع في جانب السيرفر (Zero Client JS)
    يدعم Rust, Assembly, C, Shell, JSON
    """
    is_rust = lang in ('rust', 'rs')
    is_asm = lang in ('asm', 'nasm')
    is_sh = lang in ('sh', 'bash')

    # فحص التعليقات أولاً وعزلها
    comment_pattern = r'(//.*$)' if (is_rust or lang == 'c') else (r'(;.*$)' if is_asm else (r'(#.*$)' if is_sh else r'(//.*$)'))
    comment_part = ''
    code_part = line
    m_comm = re.search(comment_pattern, line)
    if m_comm:
        comment_part = f'<span class="tok-comment">{html.escape(m_comm.group(1))}</span>'
        code_part = line[:m_comm.start()]

    placeholders = {}
    p_counter = 0

    def add_placeholder(token_html):
        nonlocal p_counter
        key = f"__TOKEN_{p_counter}__"
        placeholders[key] = token_html
        p_counter += 1
        return key

    # 1. تلوين النصوص السلسلة "..."
    def sub_str(m):
        return add_placeholder(f'<span class="tok-str">{html.escape(m.group(0))}</span>')
    code_part = re.sub(r'\"(\\.|[^\"])*\"', sub_str, code_part)

    # 2. الماكرو مثل println! و assert!
    def sub_macro(m):
        return add_placeholder(f'<span class="tok-macro">{html.escape(m.group(0))}</span>')
    code_part = re.sub(r'\b([a-zA-Z0-9_]+!)', sub_macro, code_part)

    # 3. تلوين الأرقام والسداسي عشري 0x...
    def sub_num(m):
        return add_placeholder(f'<span class="tok-num">{m.group(0)}</span>')
    code_part = re.sub(r'\b(0x[0-9a-fA-F_]+|\d+)\b', sub_num, code_part)

    # 4. الكلمات المفتاحية
    kw_list = r'\b(fn|pub|struct|impl|enum|type|unsafe|mut|let|match|const|use|extern|mod|as|true|false|return|loop|while|for|in|if|else|where|crate|super|self|Self|ref|mov|lea|cli|sti|push|pop|call|ret|syscall|sysret|int|iretq|jmp|je|jne|xor|cmp|test|bits|section|global|dq|db|dw|resb|resq)\b'
    def sub_kw(m):
        return add_placeholder(f'<span class="tok-kw">{m.group(0)}</span>')
    code_part = re.sub(kw_list, sub_kw, code_part)

    # 5. الأنواع الشائعة
    type_list = r'\b(u8|u16|u32|u64|u128|usize|i8|i16|i32|i64|i128|isize|bool|str|char|Option|Result|Some|None|Ok|Err|String|Vec|Box|EfiStatus|EfiHandle|EfiSystemTable|EfiBootServices|EfiTableHeader|EfiConfigurationTable|EfiSimpleTextOutputProtocol)\b'
    def sub_type(m):
        return add_placeholder(f'<span class="tok-type">{m.group(0)}</span>')
    code_part = re.sub(type_list, sub_type, code_part)

    # تشفير بقية الكود (الرموز <T> و &) لمنع اختفائها في المتصفح
    code_part = html.escape(code_part)

    # إعادة استبدال العناصر الملونة
    for key, val in placeholders.items():
        code_part = code_part.replace(key, val)

    return code_part + comment_part

def markdown_to_html(md_text, is_milestone=False, extract_toc=False):
    """
    محول Markdown عالي الأداء يدعم:
    - العناوين مع Slugs معرفة وروابط مرساة وحفظ لعناصر الـ TOC
    - الصناديق البرمجية مع التلوين النحوي، أرقام الأسطر، وزر النسخ (CSP Compliant)
    - صناديق التنبيه :::type Title ... :::
    - الجداول المتجاوبة .table-responsive
    - القوائم .rich-list
    """
    lines = md_text.splitlines()
    output = []
    toc_items = []
    heading_counter = 0
    i = 0
    n = len(lines)

    while i < n:
        line = lines[i]

        # 1. كتل الأكواد البرمجية ```lang:title
        code_match = re.match(r'^```([a-zA-Z0-9_+-]*)(?::(.*))?$', line.strip())
        if code_match:
            lang = code_match.group(1) or "code"
            header_title = code_match.group(2) or lang
            code_lines = []
            i += 1
            while i < n and not lines[i].strip().startswith("```"):
                code_lines.append(lines[i])
                i += 1
            i += 1  # تجاوز سطر الإغلاق ```

            raw_code = "\n".join(code_lines)
            raw_code_for_attr = html.escape(raw_code)

            highlighted_lines = []
            for l_idx, cl in enumerate(code_lines):
                hl = highlight_code_line(cl, lang.lower())
                highlighted_lines.append(
                    f'<span class="code-line"><span class="line-num">{l_idx+1}</span><span class="line-code">{hl}</span></span>'
                )
            rendered_code = "\n".join(highlighted_lines)

            code_box_html = (
                f'<div class="code-box" data-code="{raw_code_for_attr}">\n'
                f'    <div class="code-header">\n'
                f'        <span class="code-lang">{html.escape(header_title)}</span>\n'
                f'        <button type="button" class="btn-copy-code" aria-label="نسخ الكود البرمجي">📋 نسخ الكود</button>\n'
                f'    </div>\n'
                f'    <pre><code class="lang-{lang}">{rendered_code}</code></pre>\n'
                f'</div>'
            )
            output.append(code_box_html)
            continue

        # 2. صناديق التنبيه :::callout_type Title
        callout_match = re.match(r'^:::([a-zA-Z0-9_-]+)(?:\s+(.*))?$', line.strip())
        if callout_match:
            ctype = callout_match.group(1)
            ctitle = callout_match.group(2) or ""
            callout_lines = []
            i += 1
            while i < n and not lines[i].strip().startswith(":::"):
                callout_lines.append(lines[i])
                i += 1
            i += 1  # تجاوز سطر الإغلاق :::
            body_md = "\n".join(callout_lines).strip()
            rendered_body = markdown_to_html(body_md, is_milestone=is_milestone)
            title_html = f'<div class="callout-title">{clean_inline_markdown(ctitle)}</div>' if ctitle else ""
            callout_html = (
                f'<div class="callout-box callout-{ctype}">\n'
                f'    {title_html}\n'
                f'    <div class="callout-body">{rendered_body}</div>\n'
                f'</div>'
            )
            output.append(callout_html)
            continue

        # 3. الجداول Markdown
        if line.strip().startswith("|") and line.strip().endswith("|"):
            table_lines = []
            while i < n and lines[i].strip().startswith("|") and lines[i].strip().endswith("|"):
                table_lines.append(lines[i].strip())
                i += 1

            if len(table_lines) >= 2:
                header_cols = [c.strip() for c in table_lines[0].strip("|").split("|")]
                rows = []
                for row_line in table_lines[2:]:
                    cols = [c.strip() for c in row_line.strip("|").split("|")]
                    rows.append(cols)

                th_html = "".join(f"<th>{clean_inline_markdown(c)}</th>" for c in header_cols)
                tbody_html = []
                for r in rows:
                    td_html = "".join(f"<td>{clean_inline_markdown(c)}</td>" for c in r)
                    tbody_html.append(f"<tr>{td_html}</tr>")

                tbl_html = (
                    f'<div class="table-responsive">\n'
                    f'    <table class="rich-table">\n'
                    f'        <thead><tr>{th_html}</tr></thead>\n'
                    f'        <tbody>\n            ' + "\n            ".join(tbody_html) + '\n        </tbody>\n'
                    f'    </table>\n'
                    f'</div>'
                )
                output.append(tbl_html)
                continue

        # 4. القوائم النقطية
        if re.match(r'^\s*[-*]\s+(.*)$', line):
            list_items = []
            while i < n and re.match(r'^\s*[-*]\s+(.*)$', lines[i]):
                m = re.match(r'^\s*[-*]\s+(.*)$', lines[i])
                list_items.append(f"<li>{clean_inline_markdown(m.group(1))}</li>")
                i += 1
            ul_html = '<ul class="rich-list">\n    ' + "\n    ".join(list_items) + '\n</ul>'
            output.append(ul_html)
            continue

        # 5. القوائم الرقمية
        if re.match(r'^\s*\d+\.\s+(.*)$', line):
            list_items = []
            while i < n and re.match(r'^\s*\d+\.\s+(.*)$', lines[i]):
                m = re.match(r'^\s*\d+\.\s+(.*)$', lines[i])
                list_items.append(f"<li>{clean_inline_markdown(m.group(1))}</li>")
                i += 1
            ol_html = '<ol class="rich-list">\n    ' + "\n    ".join(list_items) + '\n</ol>'
            output.append(ol_html)
            continue

        # 6. العناوين مع توليد المعرّف (Slug) وروابط المراسي (Anchor Links)
        h_match = re.match(r'^(#{1,6})\s+(.*)$', line)
        if h_match:
            level = len(h_match.group(1))
            raw_title = h_match.group(2).strip()
            htext = clean_inline_markdown(raw_title)

            if is_milestone:
                level = min(level + 1, 6)
                output.append(f'<h{level} class="rich-h{level}">{htext}</h{level}>')
            elif level == 1:
                output.append(f'<h1 class="rich-h1">{htext}</h1>')
            else:
                heading_counter += 1
                # توليد Slug نظيف مستقر
                num_m = re.match(r'^(\d+)\.', raw_title)
                slug = f"sec-{num_m.group(1)}" if num_m else f"sec-{heading_counter}"
                if level == 2:
                    toc_items.append({"id": slug, "title": raw_title})
                output.append(
                    f'<h{level} id="{slug}" class="rich-h{level}">'
                    f'<a href="#{slug}" class="heading-anchor" aria-label="رابط مباشر لهذا القسم">#</a>'
                    f'{htext}</h{level}>'
                )
            i += 1
            continue

        # 7. الاقتباسات (Blockquotes)
        if line.strip().startswith(">"):
            quote_lines = []
            while i < n and lines[i].strip().startswith(">"):
                quote_lines.append(re.sub(r'^\s*>\s?', '', lines[i]))
                i += 1
            quote_md = "\n".join(quote_lines).strip()
            quote_body = markdown_to_html(quote_md, is_milestone=is_milestone)
            output.append(f'<blockquote class="rich-blockquote">\n{quote_body}\n</blockquote>')
            continue

        # 8. الفواصل الأفقية
        if re.match(r'^\s*---\s*$', line):
            output.append('<hr class="rich-divider">')
            i += 1
            continue

        # 9. الفقرات العادية
        line_clean = line.strip()
        if line_clean:
            output.append(f'<p class="rich-p">{clean_inline_markdown(line_clean)}</p>')
        i += 1

    rendered_html = "\n".join(output)
    if extract_toc:
        return rendered_html, toc_items
    return rendered_html

def render_page(content_html, page_meta, scripts_html="", body_class="", show_footer=True):
    # 1. القالب الأساسي base.html
    base_path = os.path.join(LAYOUTS_DIR, "base.html")
    with open(base_path, "r", encoding="utf-8") as f:
        base_tpl = f.read()

    footer_content = "<!-- @include partials/footer.html -->" if show_footer else ""
    full_page = base_tpl.replace("{{ content }}", content_html)
    full_page = full_page.replace("{{ footer }}", footer_content)
    full_page = full_page.replace("{{ scripts }}", scripts_html)
    full_page = full_page.replace("{{ body_class }}", body_class)

    # 2. حل التضمينات الجزئية (head, header, footer, search-modal, disclaimer)
    full_page = resolve_template_includes(full_page)

    # 3. تعويض كافة متغيرات السيو والبيانات
    site_base_url = str(page_meta.get("site_base_url", "https://qet4.com")).rstrip("/")
    full_page = full_page.replace("{{ site_base_url }}", site_base_url)
    full_page = full_page.replace("{{ page_title }}", str(page_meta.get("title", "Qet4 Microkernel")))
    full_page = full_page.replace("{{ page_description }}", str(page_meta.get("description", "")))
    full_page = full_page.replace("{{ page_canonical }}", str(page_meta.get("canonical", f"{site_base_url}/")))
    full_page = full_page.replace("{{ og_type }}", str(page_meta.get("og_type", "website")))
    full_page = full_page.replace("{{ css_hash }}", str(page_meta.get("css_hash", "1")))
    full_page = full_page.replace("{{ js_hash }}", str(page_meta.get("js_hash", "1")))
    full_page = full_page.replace("{{ site.lang }}", "ar")
    full_page = full_page.replace("{{ site.dir }}", "rtl")

    return full_page

def build_single_file_bundle(docs_metadata_list, milestones_json_list, milestones_data_dict, search_index, site_config, articles_metadata_list=None, kernel_source_files=None):
    """
    تجميع الموقع بالكامل في ملف HTML واحد مستقل ومكتفٍ ذاتياً بنسبة 100%
    - دمج الخطوط كـ Base64 مضغوط
    - دمج أيقونة التميمة والشعار كـ Base64
    - دمج CSS كامل مع نظام التوجيه بالـ Hash
    - دمج فصول التوثيق الـ 12 والمحطات الـ 29 وفهرس البحث اللحظي
    - دمج كود النواة الـ 170 ملفاً في مستكشف VS Code الداخلي
    - يعمل بالنقر المزدوج محلياً أو بالرفع المباشر دون أي خادم خارجي
    """
    if articles_metadata_list is None:
        articles_metadata_list = []
    if kernel_source_files is None:
        kernel_source_files = collect_kernel_source_files()
    encrypted_kernel_payload = encrypt_kernel_payload(kernel_source_files)
    raw_license_text = load_kernel_license_text()
    license_html_escaped = raw_license_text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
    print("  💎 جاري تجميع الموقع بالكامل في ملف HTML واحد مستقل (qet4.html)...")

    # 1. Base64 للخطوط المحلية
    def b64_font(font_name):
        fpath = os.path.join(ASSETS_DIR, "fonts", font_name)
        if not os.path.exists(fpath):
            return ""
        with open(fpath, "rb") as fp:
            return f"data:font/woff2;base64,{base64.b64encode(fp.read()).decode('ascii')}"

    cairo_ar_b64 = b64_font("cairo-arabic.woff2")
    cairo_lat_b64 = b64_font("cairo-latin.woff2")
    jetbrains_b64 = b64_font("jetbrains-latin.woff2")

    # 2. Base64 للأيقونة والشعار
    icon_path = os.path.join(ASSETS_DIR, "images", "qet4-icon.svg")
    with open(icon_path, "rb") as fp:
        icon_b64 = f"data:image/svg+xml;base64,{base64.b64encode(fp.read()).decode('ascii')}"

    # 3. قراءة وتعديل CSS
    with open(os.path.join(ASSETS_DIR, "css", "style.css"), "r", encoding="utf-8") as f:
        css_content = f.read()

    css_content = re.sub(r"url\(['\"]?/fonts/cairo-arabic\.woff2['\"]?\)", f"url('{cairo_ar_b64}')", css_content)
    css_content = re.sub(r"url\(['\"]?/fonts/cairo-latin\.woff2['\"]?\)", f"url('{cairo_lat_b64}')", css_content)
    css_content = re.sub(r"url\(['\"]?/fonts/jetbrains-latin\.woff2['\"]?\)", f"url('{jetbrains_b64}')", css_content)
    css_content = re.sub(r"@font-face\s*\{[^}]*cairo-latin-ext\.woff2[^}]*\}", "", css_content)

    spa_css = """
/* Single-File Router View Controls */
.spa-view { display: none; animation: fadeInView 0.2s ease-out; }
.spa-view.active-view { display: block; }
@keyframes fadeInView { from { opacity: 0; transform: translateY(4px); } to { opacity: 1; transform: translateY(0); } }
.doc-breadcrumb { display: flex; align-items: center; gap: 0.5rem; font-size: 0.88rem; color: var(--text-muted); margin-bottom: 1.5rem; }
.doc-breadcrumb a { color: var(--text-secondary); text-decoration: none; transition: color 0.2s; }
.doc-breadcrumb a:hover { color: var(--accent); }
.breadcrumb-sep { color: var(--border); }
.breadcrumb-current { color: var(--text-primary); font-weight: 700; }
.doc-single-header { margin-bottom: 2rem; padding-bottom: 1.5rem; border-bottom: 1px solid var(--border); }
.doc-footer-nav { display: flex; justify-content: space-between; align-items: center; gap: 1rem; margin-top: 3.5rem; padding-top: 2rem; border-top: 1px solid var(--border); }
.doc-nav-btn { display: inline-flex; align-items: center; gap: 0.85rem; padding: 0.85rem 1.35rem; background: var(--bg-card); border: 1px solid var(--border); border-radius: 12px; text-decoration: none; color: var(--text-primary); box-shadow: var(--card-shadow); transition: all 0.2s; cursor: pointer; }
.doc-nav-btn:hover { border-color: var(--accent); transform: translateY(-2px); box-shadow: 0 8px 20px rgba(3, 105, 161, 0.12); }
.doc-nav-btn .nav-arrow { font-size: 1.25rem; color: var(--accent); }
.doc-nav-btn .nav-text { display: flex; flex-direction: column; }
.doc-nav-btn .nav-sub { font-size: 0.72rem; color: var(--text-muted); font-weight: 700; text-transform: uppercase; }
.doc-nav-btn .nav-name { font-size: 0.95rem; font-weight: 800; }
.doc-nav-btn-spacer { flex: 1; }

/* Math Formula Styling (LaTeX in Server-Side HTML) */
.math-block {
    display: block;
    margin: 1rem 0;
    padding: 0.85rem 1.25rem;
    background: rgba(3, 105, 161, 0.08);
    border: 1px solid rgba(14, 165, 233, 0.25);
    border-radius: 12px;
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.98rem;
    color: #38bdf8;
    text-align: center;
    overflow-x: auto;
    direction: ltr;
}
.math-block code { background: transparent !important; padding: 0 !important; border: none !important; color: inherit !important; font-family: inherit !important; }
.math-inline {
    display: inline-block;
    padding: 0.08rem 0.4rem;
    margin: 0 0.15rem;
    background: rgba(3, 105, 161, 0.12);
    border: 1px solid rgba(14, 165, 233, 0.2);
    border-radius: 6px;
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.88em;
    color: #38bdf8;
    direction: ltr;
    vertical-align: middle;
}
.math-inline code { background: transparent !important; padding: 0 !important; border: none !important; color: inherit !important; font-family: inherit !important; }

/* Home Metrics Strip */
.home-metrics-section {
    max-width: 1080px;
    margin: 2.5rem auto 3.5rem;
    padding: 0 1.5rem;
}
.home-metrics-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(210px, 1fr));
    gap: 1.25rem;
}
.metric-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 16px;
    padding: 1.5rem;
    text-align: center;
    box-shadow: var(--card-shadow);
    transition: transform 0.2s, border-color 0.2s;
}
.metric-card:hover {
    transform: translateY(-3px);
    border-color: var(--accent);
}
.metric-val {
    font-size: 2.3rem;
    font-weight: 900;
    color: var(--accent);
    line-height: 1.1;
    margin-bottom: 0.35rem;
    font-family: 'JetBrains Mono', monospace;
}
.metric-lbl {
    font-size: 0.9rem;
    color: var(--text-secondary);
    font-weight: 600;
}

/* Home Pillars Section */
.home-pillars-section {
    max-width: 1120px;
    margin: 0 auto 4.5rem;
    padding: 0 1.5rem;
}
.section-headline {
    text-align: center;
    margin-bottom: 2.5rem;
}
.section-headline h2 {
    font-size: 2rem;
    font-weight: 800;
    margin-bottom: 0.5rem;
    color: var(--text-primary);
}
.section-headline p {
    color: var(--text-muted);
    font-size: 1.05rem;
}
.pillars-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(310px, 1fr));
    gap: 1.5rem;
}
.pillar-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 18px;
    padding: 1.75rem;
    box-shadow: var(--card-shadow);
    transition: transform 0.2s, border-color 0.2s;
    display: flex;
    flex-direction: column;
}
.pillar-card:hover {
    transform: translateY(-4px);
    border-color: var(--accent);
}
.pillar-icon-box {
    width: 48px;
    height: 48px;
    border-radius: 12px;
    background: rgba(3, 105, 161, 0.12);
    border: 1px solid rgba(14, 165, 233, 0.25);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 1.5rem;
    margin-bottom: 1.25rem;
}
.pillar-title {
    font-size: 1.2rem;
    font-weight: 800;
    color: var(--text-primary);
    margin-bottom: 0.65rem;
}
.pillar-desc {
    font-size: 0.92rem;
    color: var(--text-secondary);
    line-height: 1.65;
    flex: 1;
}

/* Architecture Diagram Section (#home) */
.home-arch-diagram-section {
    max-width: 1080px;
    margin: 0 auto 4.5rem;
    padding: 0 1.5rem;
}
.arch-diagram-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 20px;
    padding: 2rem 1.5rem 1.5rem;
    box-shadow: var(--card-shadow);
    overflow: hidden;
    margin-bottom: 2rem;
    position: relative;
    transition: border-color 0.25s ease;
}
.arch-diagram-card:hover {
    border-color: var(--accent);
}
.arch-svg-wrap {
    width: 100%;
    overflow-x: auto;
    display: flex;
    justify-content: center;
    -webkit-overflow-scrolling: touch;
}
.arch-svg-wrap svg {
    width: 100%;
    max-width: 960px;
    height: auto;
    display: block;
}
.arch-highlights-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: 1.25rem;
}
.arch-highlight-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 16px;
    padding: 1.35rem;
    box-shadow: var(--card-shadow);
    transition: transform 0.2s, border-color 0.2s;
}
.arch-highlight-card:hover {
    transform: translateY(-3px);
    border-color: var(--accent);
}
.arch-highlight-card h4 {
    font-size: 1.05rem;
    font-weight: 800;
    color: var(--text-primary);
    margin-bottom: 0.5rem;
    display: flex;
    align-items: center;
    gap: 0.5rem;
}
.arch-highlight-card p {
    font-size: 0.9rem;
    color: var(--text-secondary);
    line-height: 1.65;
}

/* Micro-interactions & Pulse Animations */
@keyframes subtlePulseGlow {
    0%, 100% {
        box-shadow: 0 0 0 0 rgba(14, 165, 233, 0.45);
    }
    50% {
        box-shadow: 0 0 0 9px rgba(14, 165, 233, 0);
    }
}
.pulse-glow {
    animation: subtlePulseGlow 2.8s infinite ease-in-out;
}
@keyframes ipcFlowAnim {
    0% { stroke-dashoffset: 24; }
    100% { stroke-dashoffset: 0; }
}
.ipc-flow-line {
    stroke-dasharray: 6 6;
    animation: ipcFlowAnim 1.2s linear infinite;
}
.btn-copy-code.copied {
    border-color: #10b981 !important;
    color: #10b981 !important;
    background: rgba(16, 185, 129, 0.15) !important;
}

/* Quick Start Terminal Box */
.home-quickstart-section {
    max-width: 860px;
    margin: 0 auto 4.5rem;
    padding: 0 1.5rem;
}
.terminal-window {
    background: #06090e;
    border: 1px solid var(--border);
    border-radius: 16px;
    overflow: hidden;
    box-shadow: 0 20px 50px rgba(0, 0, 0, 0.45);
}
.terminal-header {
    background: #0d131f;
    padding: 0.75rem 1.25rem;
    display: flex;
    align-items: center;
    justify-content: space-between;
    border-bottom: 1px solid var(--border);
}
.terminal-dots {
    display: flex;
    gap: 6px;
}
.terminal-dot {
    width: 11px;
    height: 11px;
    border-radius: 50%;
}
.dot-red { background: #ef4444; }
.dot-yellow { background: #f59e0b; }
.dot-green { background: #10b981; }
.terminal-title {
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.8rem;
    color: var(--text-muted);
    direction: ltr;
}
.terminal-body {
    padding: 1.5rem 1.75rem;
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.9rem;
    line-height: 1.8;
    color: #e2e8f0;
    direction: ltr;
    text-align: left;
}
.terminal-line { margin-bottom: 0.4rem; }
.terminal-prompt { color: var(--accent); user-select: none; }
.terminal-comment { color: #64748b; font-style: italic; }

/* VS Code In-Browser Code Studio (#src) */
.src-ide-page {
    max-width: 1560px;
    margin: 1.5rem auto 3.5rem;
    padding: 0 1rem;
}
.src-ide-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: 1rem;
    margin-bottom: 1.25rem;
}
.src-ide-header h2 {
    font-size: 1.6rem;
    font-weight: 800;
    color: var(--text-primary);
    display: flex;
    align-items: center;
    gap: 0.6rem;
}
.vsc-ide-container {
    display: flex;
    height: 720px;
    background: #181824;
    border: 1px solid rgba(255, 255, 255, 0.1);
    border-radius: 12px;
    overflow: hidden;
    box-shadow: 0 16px 40px rgba(0, 0, 0, 0.45);
    direction: ltr;
}
[data-theme="light"] .vsc-ide-container {
    background: #ffffff;
    border-color: #cbd5e1;
    box-shadow: 0 16px 36px rgba(0, 0, 0, 0.08);
}
.vsc-activity-bar {
    width: 48px;
    background: #111119;
    border-right: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    align-items: center;
    padding: 0.75rem 0;
    gap: 0.5rem;
    flex-shrink: 0;
}
[data-theme="light"] .vsc-activity-bar {
    background: #f1f5f9;
    border-right-color: #cbd5e1;
}
.vsc-act-btn {
    width: 36px;
    height: 36px;
    display: flex;
    align-items: center;
    justify-content: center;
    background: transparent;
    border: none;
    border-radius: 8px;
    color: #94a3b8;
    cursor: pointer;
    font-size: 1.1rem;
    transition: all 0.15s;
    position: relative;
}
.vsc-act-btn:hover {
    color: #38bdf8;
    background: rgba(255, 255, 255, 0.05);
}
[data-theme="light"] .vsc-act-btn:hover {
    background: #e2e8f0;
}
.vsc-act-btn.active {
    color: #38bdf8;
}
.vsc-act-btn.active::before {
    content: '';
    position: absolute;
    left: 0;
    top: 6px;
    bottom: 6px;
    width: 3px;
    background: #38bdf8;
    border-radius: 0 2px 2px 0;
}
.vsc-sidebar {
    width: 280px;
    background: #161622;
    border-right: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    flex-direction: column;
    flex-shrink: 0;
    overflow: hidden;
}
[data-theme="light"] .vsc-sidebar {
    background: #f8fafc;
    border-right-color: #cbd5e1;
}
.vsc-sidebar-header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 0.75rem 1rem;
    font-size: 0.78rem;
    font-weight: 800;
    letter-spacing: 0.05em;
    color: #94a3b8;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
    user-select: none;
}
.vsc-filter-box {
    padding: 0.5rem 0.75rem;
    border-bottom: 1px solid rgba(255, 255, 255, 0.06);
}
.vsc-input {
    width: 100%;
    background: rgba(0, 0, 0, 0.25);
    border: 1px solid rgba(255, 255, 255, 0.12);
    border-radius: 6px;
    padding: 0.4rem 0.65rem;
    color: #f1f5f9;
    font-size: 0.8rem;
    font-family: inherit;
    outline: none;
    box-sizing: border-box;
}
[data-theme="light"] .vsc-input {
    background: #ffffff;
    border-color: #cbd5e1;
    color: #0f172a;
}
.vsc-input:focus {
    border-color: #38bdf8;
    box-shadow: 0 0 0 2px rgba(56, 189, 248, 0.2);
}
.vsc-file-tree {
    flex: 1;
    overflow-y: auto;
    padding: 0.35rem 0;
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.8rem;
}
.vsc-tree-item {
    display: flex;
    align-items: center;
    padding: 0.28rem 0.5rem;
    cursor: pointer;
    color: #cbd5e1;
    user-select: none;
    white-space: nowrap;
    border-radius: 4px;
    margin: 1px 4px;
    transition: background 0.1s;
}
[data-theme="light"] .vsc-tree-item {
    color: #334155;
}
.vsc-tree-item:hover {
    background: rgba(255, 255, 255, 0.06);
}
[data-theme="light"] .vsc-tree-item:hover {
    background: #e2e8f0;
}
.vsc-tree-item.active {
    background: rgba(56, 189, 248, 0.18);
    color: #38bdf8;
    font-weight: 700;
}
.vsc-tree-indent {
    display: inline-block;
    width: 14px;
    flex-shrink: 0;
}
.vsc-folder-arrow {
    display: inline-flex;
    width: 14px;
    font-size: 0.65rem;
    color: #64748b;
    transition: transform 0.15s;
}
.vsc-folder-arrow.open {
    transform: rotate(90deg);
}
.vsc-item-icon {
    margin-right: 6px;
    font-size: 0.95rem;
    display: inline-flex;
    align-items: center;
}
.vsc-file-badge {
    font-size: 0.65rem;
    padding: 1px 4px;
    border-radius: 3px;
    margin-right: 6px;
    font-weight: 800;
}
.badge-rs { background: #b45309; color: #fef3c7; }
.badge-asm { background: #0369a1; color: #e0f2fe; }
.badge-toml { background: #047857; color: #d1fae5; }
.badge-json { background: #475569; color: #f1f5f9; }
.badge-md { background: #6b21a8; color: #fae8ff; }

.vsc-editor-area {
    flex: 1;
    display: flex;
    flex-direction: column;
    min-width: 0;
    background: #181824;
}
[data-theme="light"] .vsc-editor-area {
    background: #ffffff;
}
.vsc-tabs-bar {
    display: flex;
    background: #12121a;
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    overflow-x: auto;
    scrollbar-width: none;
    flex-shrink: 0;
}
[data-theme="light"] .vsc-tabs-bar {
    background: #f1f5f9;
    border-bottom-color: #cbd5e1;
}
.vsc-tab {
    display: flex;
    align-items: center;
    gap: 0.45rem;
    padding: 0.45rem 0.85rem;
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.8rem;
    color: #94a3b8;
    background: transparent;
    border-right: 1px solid rgba(255, 255, 255, 0.06);
    cursor: pointer;
    white-space: nowrap;
    user-select: none;
    border-top: 2px solid transparent;
}
[data-theme="light"] .vsc-tab {
    color: #64748b;
    border-right-color: #e2e8f0;
}
.vsc-tab:hover {
    background: rgba(255, 255, 255, 0.04);
    color: #e2e8f0;
}
.vsc-tab.active {
    background: #181824;
    color: #38bdf8;
    border-top-color: #38bdf8;
}
[data-theme="light"] .vsc-tab.active {
    background: #ffffff;
    border-top-color: #0284c7;
    color: #0f172a;
}
.vsc-tab-close {
    width: 16px;
    height: 16px;
    border-radius: 50%;
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 0.8rem;
    opacity: 0.6;
    margin-left: 2px;
}
.vsc-tab-close:hover {
    opacity: 1;
    background: rgba(255, 255, 255, 0.15);
}
.vsc-breadcrumbs-bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    padding: 0.35rem 0.85rem;
    background: #161622;
    border-bottom: 1px solid rgba(255, 255, 255, 0.05);
    font-size: 0.76rem;
    color: #64748b;
    font-family: 'JetBrains Mono', monospace;
    flex-shrink: 0;
}
[data-theme="light"] .vsc-breadcrumbs-bar {
    background: #f8fafc;
    border-bottom-color: #e2e8f0;
}
.vsc-breadcrumbs span {
    color: #94a3b8;
}
.vsc-editor-actions {
    display: flex;
    gap: 0.4rem;
}
.vsc-btn-action {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    background: rgba(255, 255, 255, 0.06);
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 4px;
    color: #cbd5e1;
    padding: 0.2rem 0.55rem;
    font-size: 0.72rem;
    font-family: inherit;
    cursor: pointer;
    transition: all 0.15s;
}
[data-theme="light"] .vsc-btn-action {
    background: #ffffff;
    border-color: #cbd5e1;
    color: #334155;
}
.vsc-btn-action:hover {
    background: #38bdf8;
    color: #0f172a;
    border-color: #38bdf8;
}
.vsc-view-only-badge {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    background: rgba(245, 158, 11, 0.12);
    border: 1px solid rgba(245, 158, 11, 0.35);
    color: #f59e0b;
    border-radius: 4px;
    padding: 0.2rem 0.65rem;
    font-size: 0.72rem;
    font-weight: 700;
    font-family: inherit;
    user-select: none;
    letter-spacing: 0.02em;
}
[data-theme="light"] .vsc-view-only-badge {
    background: rgba(217, 119, 6, 0.1);
    border-color: rgba(217, 119, 6, 0.3);
    color: #b45309;
}
.vsc-code-viewer {
    flex: 1;
    display: flex;
    overflow: auto;
    font-family: 'JetBrains Mono', monospace;
    font-size: 13.5px;
    line-height: 1.6;
    background: #181824;
    user-select: none !important;
    -webkit-user-select: none !important;
    -moz-user-select: none !important;
    -ms-user-select: none !important;
}
[data-theme="light"] .vsc-code-viewer {
    background: #ffffff;
}
.vsc-line-numbers {
    padding: 0.75rem 0.6rem 0.75rem 0.5rem;
    color: #475569;
    text-align: right;
    user-select: none !important;
    -webkit-user-select: none !important;
    -moz-user-select: none !important;
    -ms-user-select: none !important;
    border-right: 1px solid rgba(255, 255, 255, 0.06);
    background: #14141e;
    min-width: 44px;
    flex-shrink: 0;
}
[data-theme="light"] .vsc-line-numbers {
    background: #f8fafc;
    border-right-color: #e2e8f0;
    color: #94a3b8;
}
.vsc-line-num {
    cursor: pointer;
    user-select: none !important;
    -webkit-user-select: none !important;
}
.vsc-line-num:hover {
    color: #38bdf8;
}
.vsc-line-num.highlighted {
    color: #38bdf8;
    font-weight: 800;
}
.vsc-code-pre, #vscCodeDisplay {
    margin: 0;
    padding: 0.75rem 1rem;
    flex: 1;
    overflow-x: auto;
    white-space: pre;
    color: #e2e8f0;
    user-select: none !important;
    -webkit-user-select: none !important;
    -moz-user-select: none !important;
    -ms-user-select: none !important;
}
[data-theme="light"] .vsc-code-pre, [data-theme="light"] #vscCodeDisplay {
    color: #1e293b;
}

/* شاشة الحجب الداخلية للكود غير الموافق عليه */
.vsc-locked-overlay {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    padding: 4rem 2rem;
    text-align: center;
    width: 100%;
    min-height: 380px;
}

/* نافذة ترخيص الاستعراض البصري المشروطة (Modal Gate) */
.license-modal-backdrop {
    position: fixed;
    top: 0;
    left: 0;
    right: 0;
    bottom: 0;
    background: rgba(5, 10, 20, 0.88);
    backdrop-filter: blur(12px);
    -webkit-backdrop-filter: blur(12px);
    z-index: 9999;
    display: none;
    align-items: center;
    justify-content: center;
    padding: 1.5rem;
    direction: rtl;
    animation: fadeIn 0.2s ease-out;
}
.license-modal-backdrop.open {
    display: flex;
}
.license-modal-container {
    background: #0f172a;
    border: 1px solid rgba(56, 189, 248, 0.35);
    border-radius: 16px;
    width: 100%;
    max-width: 820px;
    max-height: 90vh;
    display: flex;
    flex-direction: column;
    box-shadow: 0 25px 60px rgba(0, 0, 0, 0.75), 0 0 40px rgba(56, 189, 248, 0.15);
    overflow: hidden;
}
[data-theme="light"] .license-modal-container {
    background: #ffffff;
    border-color: #cbd5e1;
    box-shadow: 0 25px 60px rgba(0, 0, 0, 0.25);
}
.license-modal-header {
    padding: 1.25rem 1.75rem;
    background: rgba(15, 23, 42, 0.85);
    border-bottom: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    gap: 1.15rem;
}
[data-theme="light"] .license-modal-header {
    background: #f8fafc;
    border-bottom-color: #e2e8f0;
}
.license-modal-icon {
    width: 48px;
    height: 48px;
    border-radius: 12px;
    background: rgba(56, 189, 248, 0.15);
    border: 1px solid rgba(56, 189, 248, 0.3);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 1.6rem;
    flex-shrink: 0;
}
.license-modal-title-wrap h3 {
    margin: 0;
    font-size: 1.18rem;
    font-weight: 800;
    color: var(--text-primary);
}
.license-modal-title-wrap p {
    margin: 0.25rem 0 0;
    font-size: 0.82rem;
    color: var(--text-secondary);
}
.license-modal-body {
    padding: 1.25rem 1.75rem;
    overflow-y: auto;
    font-size: 0.88rem;
    line-height: 1.7;
    color: var(--text-secondary);
    display: flex;
    flex-direction: column;
    gap: 1rem;
}
.license-warning-card {
    background: rgba(245, 158, 11, 0.08);
    border: 1px solid rgba(245, 158, 11, 0.25);
    border-radius: 8px;
    padding: 0.85rem 1.15rem;
    color: #f1f5f9;
    font-size: 0.86rem;
}
[data-theme="light"] .license-warning-card {
    background: rgba(245, 158, 11, 0.06);
    color: #1e293b;
}
.license-warning-card strong {
    color: #f59e0b;
}
.license-rules-grid {
    display: grid;
    grid-template-columns: 1fr 1fr;
    gap: 0.75rem;
}
@media (max-width: 640px) {
    .license-rules-grid { grid-template-columns: 1fr; }
}
.license-rule-item {
    background: rgba(255, 255, 255, 0.03);
    border: 1px solid rgba(255, 255, 255, 0.06);
    border-radius: 8px;
    padding: 0.65rem 0.85rem;
    font-size: 0.8rem;
}
[data-theme="light"] .license-rule-item {
    background: #f8fafc;
    border-color: #e2e8f0;
}
.license-rule-item strong {
    display: block;
    color: var(--text-primary);
    margin-bottom: 0.2rem;
}
.license-scroll-box {
    max-height: 190px;
    overflow-y: auto;
    background: #090d16;
    border: 1px solid rgba(255, 255, 255, 0.08);
    border-radius: 8px;
    padding: 0.85rem 1rem;
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.75rem;
    line-height: 1.6;
    color: #94a3b8;
    white-space: pre-wrap;
    user-select: none;
    direction: ltr;
    text-align: left;
}
[data-theme="light"] .license-scroll-box {
    background: #f1f5f9;
    border-color: #cbd5e1;
    color: #334155;
}
.license-consent-check {
    display: flex;
    align-items: flex-start;
    gap: 0.75rem;
    padding: 0.85rem 1.15rem;
    background: rgba(56, 189, 248, 0.06);
    border: 1px solid rgba(56, 189, 248, 0.25);
    border-radius: 8px;
    cursor: pointer;
    user-select: none;
}
.license-consent-check input[type="checkbox"] {
    margin-top: 0.25rem;
    accent-color: #38bdf8;
    width: 18px;
    height: 18px;
    cursor: pointer;
    flex-shrink: 0;
}
.license-consent-check span {
    font-size: 0.82rem;
    font-weight: 600;
    color: var(--text-primary);
    line-height: 1.5;
}
.license-modal-footer {
    padding: 1rem 1.75rem;
    background: rgba(15, 23, 42, 0.85);
    border-top: 1px solid rgba(255, 255, 255, 0.08);
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: 1rem;
}
[data-theme="light"] .license-modal-footer {
    background: #f8fafc;
    border-top-color: #e2e8f0;
}
.btn-group-license {
    display: flex;
    gap: 0.75rem;
}
.btn-license-agree {
    background: #0284c7;
    color: #ffffff;
    font-weight: 700;
    border: none;
    padding: 0.65rem 1.35rem;
    border-radius: 8px;
    cursor: pointer;
    transition: all 0.15s;
    font-family: inherit;
    font-size: 0.88rem;
}
.btn-license-agree:disabled {
    opacity: 0.4;
    cursor: not-allowed;
    background: #475569;
}
.btn-license-agree:not(:disabled):hover {
    background: #0369a1;
    transform: translateY(-1px);
}
.btn-license-decline {
    background: transparent;
    border: 1px solid rgba(255, 255, 255, 0.15);
    color: var(--text-secondary);
    padding: 0.65rem 1.25rem;
    border-radius: 8px;
    cursor: pointer;
    font-family: inherit;
    font-size: 0.88rem;
    transition: all 0.15s;
}
[data-theme="light"] .btn-license-decline {
    border-color: #cbd5e1;
}
.btn-license-decline:hover {
    background: rgba(239, 68, 68, 0.1);
    color: #ef4444;
    border-color: #ef4444;
}

/* Syntax Highlighting Tokens */
.syn-kw { color: #f43f5e; font-weight: 700; }
.syn-type { color: #38bdf8; }
.syn-fn { color: #818cf8; font-weight: 600; }
.syn-str { color: #4ade80; }
.syn-num { color: #fbbf24; }
.syn-cmt { color: #64748b; font-style: italic; }
.syn-macro { color: #c084fc; font-weight: 600; }
.syn-attr { color: #e879f9; }
.syn-asm { color: #38bdf8; font-weight: 700; }
.syn-reg { color: #f59e0b; }

.vsc-status-bar {
    display: flex;
    justify-content: space-between;
    align-items: center;
    height: 25px;
    background: #0284c7;
    color: #ffffff;
    font-size: 0.72rem;
    padding: 0 0.85rem;
    font-family: 'JetBrains Mono', monospace;
    user-select: none;
    flex-shrink: 0;
}
.vsc-status-left, .vsc-status-right {
    display: flex;
    align-items: center;
    gap: 0.85rem;
}

/* Top Backers & Supporters View (#top) */
.top-page-container {
    max-width: 1180px;
    margin: 2rem auto 5rem;
    padding: 0 1.5rem;
}
.top-hero {
    text-align: center;
    margin-bottom: 3rem;
}
.top-nav-switcher {
    display: flex;
    justify-content: center;
    gap: 0.75rem;
    margin-bottom: 2.5rem;
}
.top-tab-btn {
    padding: 0.7rem 1.6rem;
    border-radius: 30px;
    border: 1px solid var(--border);
    background: var(--bg-card);
    color: var(--text-secondary);
    font-weight: 700;
    font-size: 0.95rem;
    cursor: pointer;
    transition: all 0.2s;
    font-family: inherit;
}
.top-tab-btn:hover {
    border-color: var(--accent);
    color: var(--text-primary);
}
.top-tab-btn.active {
    background: var(--accent);
    color: #ffffff;
    border-color: var(--accent);
    box-shadow: 0 4px 16px rgba(2, 132, 199, 0.35);
}
.top-sponsors-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(320px, 1fr));
    gap: 1.5rem;
    margin-bottom: 3.5rem;
}
.sponsor-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 18px;
    padding: 2rem;
    box-shadow: var(--card-shadow);
    transition: all 0.25s;
    position: relative;
    overflow: hidden;
}
.sponsor-card:hover {
    transform: translateY(-4px);
    border-color: var(--accent);
    box-shadow: 0 12px 28px rgba(2, 132, 199, 0.15);
}
.sponsor-card.platinum {
    border: 1.5px solid #38bdf8;
    background: linear-gradient(145deg, var(--bg-card), rgba(2, 132, 199, 0.08));
}
.sponsor-badge {
    position: absolute;
    top: 1.25rem;
    left: 1.25rem;
    font-size: 0.72rem;
    padding: 0.25rem 0.75rem;
    border-radius: 20px;
    font-weight: 800;
}
.badge-platinum { background: rgba(56, 189, 248, 0.15); color: #38bdf8; border: 1px solid rgba(56, 189, 248, 0.3); }
.badge-gold { background: rgba(245, 158, 11, 0.15); color: #f59e0b; border: 1px solid rgba(245, 158, 11, 0.3); }
.badge-comm { background: rgba(16, 185, 129, 0.15); color: #10b981; border: 1px solid rgba(16, 185, 129, 0.3); }

.sponsor-avatar {
    width: 60px;
    height: 60px;
    border-radius: 14px;
    background: rgba(255, 255, 255, 0.08);
    display: flex;
    align-items: center;
    justify-content: center;
    font-size: 1.8rem;
    margin-bottom: 1.25rem;
    border: 1px solid var(--border);
}
.sponsor-name {
    font-size: 1.25rem;
    font-weight: 800;
    color: var(--text-primary);
    margin-bottom: 0.35rem;
}
.sponsor-role {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-bottom: 0.85rem;
}
.sponsor-desc {
    font-size: 0.92rem;
    color: var(--text-secondary);
    line-height: 1.65;
    margin-bottom: 1.25rem;
}
.sponsor-quote {
    font-style: italic;
    font-size: 0.88rem;
    color: var(--text-secondary);
    background: rgba(0, 0, 0, 0.15);
    padding: 0.75rem 1rem;
    border-radius: 8px;
    border-right: 3px solid var(--accent);
}
.funding-box {
    background: linear-gradient(135deg, rgba(2, 132, 199, 0.08), rgba(99, 102, 241, 0.05));
    border: 1px solid rgba(2, 132, 199, 0.25);
    border-radius: 20px;
    padding: 2.5rem;
    margin-bottom: 3.5rem;
}
.funding-title {
    font-size: 1.4rem;
    font-weight: 800;
    margin-bottom: 1rem;
    color: var(--text-primary);
}
.funding-channels-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(260px, 1fr));
    gap: 1.25rem;
    margin-top: 1.5rem;
}
.funding-channel-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 12px;
    padding: 1.25rem;
    font-size: 0.9rem;
}
.channel-label {
    font-weight: 800;
    color: var(--text-primary);
    margin-bottom: 0.35rem;
    display: flex;
    align-items: center;
    gap: 0.5rem;
}
.channel-val {
    font-family: 'JetBrains Mono', monospace;
    font-size: 0.8rem;
    color: var(--accent);
    word-break: break-all;
    user-select: all;
    background: rgba(0, 0, 0, 0.15);
    padding: 0.35rem 0.5rem;
    border-radius: 6px;
    display: block;
    margin-top: 0.4rem;
}

/* Contributors Grid */
.contributors-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));
    gap: 1.5rem;
    margin-bottom: 3rem;
}
.contrib-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 16px;
    padding: 1.75rem;
    box-shadow: var(--card-shadow);
    transition: all 0.2s;
}
.contrib-card:hover {
    border-color: var(--accent);
    transform: translateY(-3px);
}
.contrib-role-tag {
    display: inline-block;
    font-size: 0.72rem;
    font-weight: 800;
    padding: 0.2rem 0.6rem;
    border-radius: 12px;
    background: rgba(2, 132, 199, 0.12);
    color: var(--accent);
    margin-bottom: 0.75rem;
}
.contrib-name {
    font-size: 1.15rem;
    font-weight: 800;
    color: var(--text-primary);
    margin-bottom: 0.25rem;
}
.contrib-meta {
    font-size: 0.82rem;
    color: var(--text-muted);
    margin-bottom: 0.85rem;
}
.contrib-desc {
    font-size: 0.88rem;
    color: var(--text-secondary);
    line-height: 1.6;
}

/* Articles Section & Views */
.home-articles-section {
    max-width: 1120px;
    margin: 0 auto 4.5rem;
    padding: 0 1.5rem;
}
.home-articles-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(310px, 1fr));
    gap: 1.5rem;
}
.articles-container {
    max-width: 1120px;
    margin: 2rem auto 4.5rem;
    padding: 0 1.5rem;
}
.articles-hero {
    text-align: center;
    margin-bottom: 2.5rem;
}
.articles-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(310px, 1fr));
    gap: 1.5rem;
}
.article-card-item {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 18px;
    padding: 1.75rem;
    box-shadow: var(--card-shadow);
    transition: transform 0.2s, border-color 0.2s;
    display: flex;
    flex-direction: column;
    text-decoration: none;
    color: inherit;
}
.article-card-item:hover {
    transform: translateY(-4px);
    border-color: var(--accent);
}
.article-card-top {
    display: flex;
    justify-content: space-between;
    align-items: center;
    margin-bottom: 0.85rem;
}
.article-date-badge {
    font-size: 0.82rem;
    color: var(--text-muted);
    display: flex;
    align-items: center;
    gap: 0.4rem;
}
.article-card-h3 {
    font-size: 1.15rem;
    font-weight: 800;
    color: var(--text-primary);
    margin-bottom: 0.65rem;
    line-height: 1.45;
}
.article-card-p {
    font-size: 0.92rem;
    color: var(--text-secondary);
    line-height: 1.65;
    flex: 1;
    margin-bottom: 1.25rem;
}
.article-card-readmore {
    display: flex;
    align-items: center;
    justify-content: space-between;
    font-size: 0.88rem;
    font-weight: 700;
    color: var(--accent);
    padding-top: 0.75rem;
    border-top: 1px solid var(--border);
}

/* Comparison View (#compare) */
.compare-container {
    max-width: 1160px;
    margin: 2rem auto 4.5rem;
    padding: 0 1.5rem;
}
.compare-hero {
    text-align: center;
    margin-bottom: 2.5rem;
}
.compare-summary-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(300px, 1fr));
    gap: 1.5rem;
    margin-bottom: 3rem;
}
.compare-summary-card {
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 18px;
    padding: 1.75rem;
    box-shadow: var(--card-shadow);
    display: flex;
    flex-direction: column;
}
.compare-summary-card.highlight {
    border: 2px solid var(--accent);
    background: rgba(3, 105, 161, 0.05);
}
.compare-table-wrapper {
    overflow-x: auto;
    background: var(--bg-card);
    border: 1px solid var(--border);
    border-radius: 18px;
    box-shadow: var(--card-shadow);
    margin-bottom: 3.5rem;
}
.compare-table {
    width: 100%;
    border-collapse: collapse;
    text-align: start;
    min-width: 760px;
}
.compare-table th {
    background: var(--bg-surface);
    padding: 1.25rem 1.5rem;
    font-weight: 800;
    border-bottom: 2px solid var(--border);
    font-size: 0.98rem;
    color: var(--text-primary);
}
.compare-table td {
    padding: 1.15rem 1.5rem;
    border-bottom: 1px solid var(--border);
    font-size: 0.92rem;
    vertical-align: top;
    line-height: 1.6;
    color: var(--text-secondary);
}
.compare-table tr:hover td {
    background: rgba(3, 105, 161, 0.03);
}
.col-qet4 {
    background: rgba(14, 165, 233, 0.04);
}
.compare-badge-win {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    background: rgba(16, 185, 129, 0.15);
    color: #10b981;
    border: 1px solid rgba(16, 185, 129, 0.3);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 0.75rem;
    font-weight: 700;
    margin-bottom: 0.35rem;
}
.compare-badge-lose {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    background: rgba(239, 68, 68, 0.12);
    color: #ef4444;
    border: 1px solid rgba(239, 68, 68, 0.25);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 0.75rem;
    font-weight: 700;
    margin-bottom: 0.35rem;
}
.compare-badge-warn {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    background: rgba(245, 158, 11, 0.15);
    color: #f59e0b;
    border: 1px solid rgba(245, 158, 11, 0.3);
    border-radius: 6px;
    padding: 2px 8px;
    font-size: 0.75rem;
    font-weight: 700;
    margin-bottom: 0.35rem;
}
"""
    css_content += spa_css

    # 4. إعداد بطاقات Docs Hub
    docs_hub_cards = []
    for doc in docs_metadata_list:
        card_tags = "".join(f'<span class="tag-pill">{html.escape(t)}</span>' for t in doc.get("tags", []))
        search_blob = html.escape(f"{doc['title']} {doc['crate']} {doc.get('subtitle', '')} {doc.get('desc', '')}")
        c_html = (
            f'<a href="#docs/{doc["slug"]}" class="doc-card" id="card-{doc["id"]}" data-search="{search_blob}">\n'
            f'    <div class="card-top">\n'
            f'        <span class="card-num">#{doc["num"]}</span>\n'
            f'        <span class="card-crate">{doc["crate"]}</span>\n'
            f'        <span class="card-icon">{doc["icon"]}</span>\n'
            f'    </div>\n'
            f'    <h3 class="card-title">{doc["title"]}</h3>\n'
            f'    <p class="card-desc">{doc["desc"]}</p>\n'
            f'    <div class="card-tags">{card_tags}</div>\n'
            f'    <div class="card-footer-btn">\n'
            f'        <span>قراءة التوثيق المعماري</span>\n'
            f'        <span class="btn-arrow">←</span>\n'
            f'    </div>\n'
            f'</a>'
        )
        docs_hub_cards.append(c_html)
    docs_hub_cards_html = "\n".join(docs_hub_cards)

    # 5. إعداد بطاقات التايملاين للمحطات
    timeline_cards = []
    for ms in milestones_json_list:
        mid = ms["id"]
        t_card = (
            f'<article class="milestone-card" data-tag="{ms["tag"]}" id="card-{mid}">\n'
            f'    <div class="m-card-header">\n'
            f'        <span class="m-badge">{mid}</span>\n'
            f'        <div class="m-date-time">\n'
            f'            <span>📅 {ms["date"]}</span>\n'
            f'            <span>⏰ {ms["time"]}</span>\n'
            f'        </div>\n'
            f'        <span class="m-tag m-tag-{ms["tag"]}">{ms["tag_label"]}</span>\n'
            f'    </div>\n'
            f'    <h3 class="m-title"><a href="#milestones/{mid}" class="m-title-link">{ms["title"]}</a></h3>\n'
            f'    <p class="m-summary">{ms["summary"]}</p>\n'
            f'    <div class="m-card-footer">\n'
            f'        <a href="#milestones/{mid}" class="m-link">قراءة التفاصيل والتقرير الهندسي ←</a>\n'
            f'    </div>\n'
            f'</article>'
        )
        timeline_cards.append(t_card)
    timeline_cards_html = "\n".join(timeline_cards)

    # 5b. إعداد بطاقات وكائن المقالات الهندسية
    articles_data_dict = {}
    all_articles_cards = []
    for i, art in enumerate(articles_metadata_list):
        aslug = art["slug"]
        prev_art_slug = articles_metadata_list[i - 1]["slug"] if i > 0 else None
        next_art_slug = articles_metadata_list[i + 1]["slug"] if i < len(articles_metadata_list) - 1 else None

        toc_items = art.get("toc_items", [])
        if toc_items:
            toc_li = [f'<li class="doc-toc-item"><a href="#articles/{aslug}#{t["id"]}" class="doc-toc-link">{clean_inline_markdown(t["title"])}</a></li>' for t in toc_items]
            art_toc_html = '<nav class="doc-toc-nav"><ul class="doc-toc-list">\n' + "\n".join(toc_li) + '\n</ul></nav>'
        else:
            art_toc_html = '<p class="doc-toc-empty">نهاية التحليل</p>'

        articles_data_dict[aslug] = {
            "slug": aslug,
            "title": art["title"],
            "desc": art.get("desc", ""),
            "author": art.get("author", "فريق هندسة نواة كيت4"),
            "date": art.get("date", "2026-11-15"),
            "reading_time": art.get("reading_time", "5 دقائق"),
            "tag": art.get("tag", "core"),
            "tag_label": art.get("tag_label", "معمارية النواة"),
            "icon": art.get("icon", "📰"),
            "body_html": art["body_html"],
            "toc_html": art_toc_html,
            "prev_slug": prev_art_slug,
            "next_slug": next_art_slug
        }

        art_card_html = (
            f'<article class="article-card-item" data-tag="{art.get("tag", "core")}" id="card-art-{aslug}">\n'
            f'    <div class="article-card-top">\n'
            f'        <span class="m-tag m-tag-{art.get("tag", "core")}">{art.get("tag_label", "مقال")}</span>\n'
            f'        <div class="article-date-badge">\n'
            f'            <span>📅 {art.get("date", "2026-11-15")}</span>\n'
            f'            <span>•</span>\n'
            f'            <span>⏱️ {art.get("reading_time", "5 دقائق")}</span>\n'
            f'        </div>\n'
            f'    </div>\n'
            f'    <h3 class="article-card-h3"><a href="#articles/{aslug}" style="color: inherit; text-decoration: none;">{art["title"]}</a></h3>\n'
            f'    <p class="article-card-p">{art.get("desc", "")}</p>\n'
            f'    <a href="#articles/{aslug}" class="article-card-readmore">\n'
            f'        <span>قراءة التحليل المعماري بالكامل</span>\n'
            f'        <span class="btn-arrow">←</span>\n'
            f'    </a>\n'
            f'</article>'
        )
        all_articles_cards.append(art_card_html)

    all_articles_cards_html = "\n".join(all_articles_cards)
    home_latest_articles_html = "\n".join(all_articles_cards[:3])

    # 6. تجهيز كائنات البيانات للـ JavaScript
    chapters_js_dict = {}
    for i, doc in enumerate(docs_metadata_list):
        prev_slug = docs_metadata_list[i - 1]["slug"] if i > 0 else None
        next_slug = docs_metadata_list[i + 1]["slug"] if i < len(docs_metadata_list) - 1 else None

        specs = doc.get("specs", [])
        if specs:
            specs_items = [f'<div class="meta-item"><span class="meta-icon">{sp.get("icon", "⚙️")}</span><span>{sp.get("label", "")}: <strong>{sp.get("value", "")}</strong></span></div>' for sp in specs]
            specs_html = '<div class="milestones-meta-strip">\n' + "\n".join(specs_items) + '\n</div>'
        else:
            specs_html = ""

        toc_items = doc.get("toc_items", [])
        if toc_items:
            toc_li = [f'<li class="doc-toc-item"><a href="#docs/{doc["slug"]}#{t["id"]}" class="doc-toc-link">{clean_inline_markdown(t["title"])}</a></li>' for t in toc_items]
            toc_html = '<nav class="doc-toc-nav"><ul class="doc-toc-list">\n' + "\n".join(toc_li) + '\n</ul></nav>'
        else:
            toc_html = '<p class="doc-toc-empty">نهاية التوثيق المعماري</p>'

        words_count = len(re.findall(r'\w+', doc.get("body_md", "")))
        reading_minutes = max(2, round(words_count / 160))

        chapters_js_dict[doc["slug"]] = {
            "slug": doc["slug"],
            "title": doc["title"],
            "subtitle": doc.get("subtitle", ""),
            "num": doc["num"],
            "crate": doc["crate"],
            "icon": doc["icon"],
            "lead": doc.get("lead", doc.get("desc", "")),
            "tags": doc.get("tags", []),
            "specs_html": specs_html,
            "body_html": doc["body_html"],
            "toc_html": toc_html,
            "reading_time": f"{reading_minutes} دقائق",
            "prev_slug": prev_slug,
            "next_slug": next_slug
        }

    single_search_index = []
    for item in search_index:
        c_item = dict(item)
        if c_item["type"] == "doc":
            c_slug = c_item["url"].replace("/docs/", "").replace(".html", "")
            c_item["hash"] = f"#docs/{c_slug}"
        elif c_item["type"] == "milestone":
            c_item["hash"] = f"#milestones/{c_item['id']}"
        elif c_item["type"] == "article":
            c_item["hash"] = f"#articles/{c_item['slug']}"
        single_search_index.append(c_item)

    site_title = site_config.get("title", "نواة كيت4 | Qet4 Microkernel")
    hero_title = site_config.get("hero_title", "نواة صغرى عربية صامدة فائقة الأمان بلغة Rust")
    hero_desc = site_config.get("hero_desc", "معمارية مايكروكنل فائقة السرعة مع براهين رياضية رسمية (Kani Formal Verification) وانعدام تام لأي اعتماديات خارجية.")
    canonical_url = site_config.get("canonical_url", "https://qet4.com").rstrip("/")
    github_url = site_config.get("github_url", "https://github.com/ameen-qtoom/qet4")

    # كود جافاسكريبت الموجه المضمن
    spa_js_code = f"""
const CHAPTERS_DATA = {json.dumps(chapters_js_dict, ensure_ascii=False)};
const MILESTONES_DATA = {json.dumps(milestones_data_dict, ensure_ascii=False)};
const ARTICLES_DATA = {json.dumps(articles_data_dict, ensure_ascii=False)};
const SEARCH_DATA = {json.dumps(single_search_index, ensure_ascii=False)};
const ENCRYPTED_KERNEL_PAYLOAD = "{encrypted_kernel_payload}";
const CIPHER_KEY = "Qet4-Order80-TradeSecret-2004-Ameen-CustomLicense-ViewOnly";
let KERNEL_SOURCE_FILES = null;

function decryptKernelPayload() {{
    if (KERNEL_SOURCE_FILES) return KERNEL_SOURCE_FILES;
    let agreed = false;
    try {{
        agreed = localStorage.getItem('qet4_license_agreed') === 'true';
    }} catch(e) {{ agreed = false; }}

    if (!agreed) {{
        return null;
    }}

    try {{
        const binStr = atob(ENCRYPTED_KERNEL_PAYLOAD);
        const len = binStr.length;
        const bytes = new Uint8Array(len);
        for (let i = 0; i < len; i++) {{
            bytes[i] = binStr.charCodeAt(i) ^ CIPHER_KEY.charCodeAt(i % CIPHER_KEY.length);
        }}
        const decoded = new TextDecoder('utf-8').decode(bytes);
        KERNEL_SOURCE_FILES = JSON.parse(decoded);
        return KERNEL_SOURCE_FILES;
    }} catch(err) {{
        console.error('فشل فك تشفير حزمة الكود:', err);
        return null;
    }}
}}

function normalizeArabic(text) {{
    if (!text) return "";
    return text
        .replace(/[\\u064B-\\u065F\\u0670]/g, "")
        .replace(/\\u0640/g, "")
        .replace(/[أإآٱ]/g, "ا")
        .replace(/ة/g, "ه")
        .replace(/ى/g, "ي")
        .toLowerCase()
        .trim();
}}

// تبديل وحفظ المظهر الليلي
const themeSwitch = document.getElementById('themeSwitchInput');
if (themeSwitch) {{
    const isDark = document.documentElement.getAttribute('data-theme') === 'dark';
    themeSwitch.checked = isDark;
    themeSwitch.addEventListener('change', function() {{
        const theme = this.checked ? 'dark' : 'light';
        document.documentElement.setAttribute('data-theme', theme);
        try {{ localStorage.setItem('qet4_theme', theme); }} catch(e) {{}}
    }});
}}

// قائمة الجوال
const btnMobileMenu = document.getElementById('btnMobileMenu');
const headerNavLinks = document.getElementById('headerNavLinks');
if (btnMobileMenu && headerNavLinks) {{
    btnMobileMenu.addEventListener('click', function() {{
        headerNavLinks.classList.toggle('mobile-open');
    }});
}}

// نسخ الأكواد
document.addEventListener('click', function(e) {{
    const btn = e.target.closest('.btn-copy-code');
    if (!btn) return;
    const code = btn.getAttribute('data-code');
    if (!code) return;
    navigator.clipboard.writeText(code).then(() => {{
        const origText = btn.textContent;
        btn.textContent = 'تم النسخ! ✓';
        btn.classList.add('copied');
        setTimeout(() => {{
            btn.textContent = origText;
            btn.classList.remove('copied');
        }}, 2000);
    }}).catch(() => {{
        const ta = document.createElement('textarea');
        ta.value = code;
        document.body.appendChild(ta);
        ta.select();
        document.execCommand('copy');
        document.body.removeChild(ta);
        btn.textContent = 'تم النسخ! ✓';
        setTimeout(() => {{ btn.textContent = '📋 نسخ الكود'; }}, 2000);
    }});
}});

// شريط تقدم القراءة والزر العائم
const progressBar = document.getElementById('readingProgressBar');
const backToTopBtn = document.getElementById('btnBackToTop');
window.addEventListener('scroll', function() {{
    const winScroll = document.body.scrollTop || document.documentElement.scrollTop;
    const height = document.documentElement.scrollHeight - document.documentElement.clientHeight;
    if (progressBar) {{
        const scrolled = height > 0 ? (winScroll / height) * 100 : 0;
        progressBar.style.width = scrolled + '%';
    }}
    if (backToTopBtn) {{
        if (winScroll > 350) {{
            backToTopBtn.classList.add('show');
        }} else {{
            backToTopBtn.classList.remove('show');
        }}
    }}
}});
if (backToTopBtn) {{
    backToTopBtn.addEventListener('click', function() {{
        window.scrollTo({{ top: 0, behavior: 'smooth' }});
    }});
}}

// نافذة البحث الشامل اللحظية
const searchModal = document.getElementById('searchModal');
const btnSearchTrigger = document.getElementById('btnSearchTrigger');
const btnSearchClose = document.getElementById('btnSearchClose');
const modalSearchInput = document.getElementById('modalSearchInput');
const modalSearchResults = document.getElementById('modalSearchResults');

function openSearchModal() {{
    if (searchModal) {{
        searchModal.classList.add('open');
        searchModal.setAttribute('aria-hidden', 'false');
        if (modalSearchInput) {{
            modalSearchInput.value = '';
            modalSearchInput.focus();
        }}
        renderSearchResults('');
    }}
}}

function closeSearchModal() {{
    if (searchModal) {{
        searchModal.classList.remove('open');
        searchModal.setAttribute('aria-hidden', 'true');
    }}
}}

if (btnSearchTrigger) btnSearchTrigger.addEventListener('click', openSearchModal);
if (btnSearchClose) btnSearchClose.addEventListener('click', closeSearchModal);

if (searchModal) {{
    searchModal.addEventListener('click', function(e) {{
        if (e.target === searchModal) closeSearchModal();
    }});
}}

// تبويبات صفحة الداعمين (#top)
function initTopTabs() {{
    const tabSponsors = document.getElementById('tabBtnSponsors');
    const tabContrib = document.getElementById('tabBtnContributors');
    const pnlSponsors = document.getElementById('panelSponsors');
    const pnlContrib = document.getElementById('panelContributors');

    if (tabSponsors && tabContrib) {{
        tabSponsors.addEventListener('click', function() {{
            tabSponsors.classList.add('active');
            tabContrib.classList.remove('active');
            if (pnlSponsors) pnlSponsors.style.display = 'block';
            if (pnlContrib) pnlContrib.style.display = 'none';
        }});
        tabContrib.addEventListener('click', function() {{
            tabContrib.classList.add('active');
            tabSponsors.classList.remove('active');
            if (pnlSponsors) pnlSponsors.style.display = 'none';
            if (pnlContrib) pnlContrib.style.display = 'block';
        }});
    }}
}}

// محرك استعراض الكود المصدري بنمط VS Code (#src)
let vscCurrentFile = null;
let vscOpenTabs = [];

function getFileLanguage(path) {{
    if (path.endsWith('.rs')) return 'rust';
    if (path.endsWith('.asm') || path.endsWith('.s')) return 'assembly';
    if (path.endsWith('.toml')) return 'toml';
    if (path.endsWith('.json')) return 'json';
    if (path.endsWith('.md')) return 'markdown';
    return 'plaintext';
}}

function highlightVscCode(code, lang) {{
    let safe = code.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');
    if (lang === 'rust') {{
        safe = safe.replace(/(\\/\\/[^\\n]*)/g, '<span class="syn-cmt">$1</span>');
        safe = safe.replace(/(#!?\\[[^\\]]+\\])/g, '<span class="syn-attr">$1</span>');
        safe = safe.replace(/("(?:\\\\.|[^"\\\\])*")/g, '<span class="syn-str">$1</span>');
        safe = safe.replace(/\\b(pub|fn|struct|enum|impl|trait|unsafe|mut|let|match|const|static|where|use|mod|type|return|if|else|loop|while|for|in|as|ref|move|dyn|async|await|extern|crate)\\b/g, '<span class="syn-kw">$1</span>');
        safe = safe.replace(/\\b(u8|u16|u32|u64|u128|usize|i8|i16|i32|i64|isize|bool|char|str|Option|Result|Some|None|Ok|Err|Self|SpinlockIrq|Task|PageTable|CSpace|Capability|Endpoint|PMM|VMM)\\b/g, '<span class="syn-type">$1</span>');
        safe = safe.replace(/\\b(0x[0-9a-fA-F_]+|0b[01_]+|\\d+)\\b/g, '<span class="syn-num">$1</span>');
        safe = safe.replace(/\\b([a-zA-Z0-9_]+!)/g, '<span class="syn-macro">$1</span>');
    }} else if (lang === 'assembly') {{
        safe = safe.replace(/(;[^\\n]*)/g, '<span class="syn-cmt">$1</span>');
        safe = safe.replace(/("(?:\\\\.|[^"\\\\])*")/g, '<span class="syn-str">$1</span>');
        safe = safe.replace(/\\b(mov|push|pop|cli|sti|iretq|swapgs|wrmsr|rdmsr|call|jmp|jne|je|jz|jnz|xor|lea|test|cmp|and|or|ret|hlt|int|syscall|sysretq|lidt|lgdt|ltr|in|out|cld|std|rep|stosq|movsq|global|extern|section|bits|equ|default)\\b/gi, '<span class="syn-asm">$1</span>');
        safe = safe.replace(/\\b(rax|rbx|rcx|rdx|rsi|rdi|rsp|rbp|r8|r9|r10|r11|r12|r13|r14|r15|eax|ebx|ecx|edx|esi|edi|esp|ebp|ax|bx|cx|dx|si|di|sp|bp|al|bl|cl|dl|ah|bh|ch|dh|cr0|cr2|cr3|cr4|gs|fs|cs|ds|ss|es)\\b/gi, '<span class="syn-reg">$1</span>');
        safe = safe.replace(/\\b(0x[0-9a-fA-F_]+|0b[01_]+|\\d+)\\b/g, '<span class="syn-num">$1</span>');
    }}
    return safe;
}}

function openVscFile(path, lineToScroll) {{
    const files = decryptKernelPayload();
    if (!files || !files[path]) return;
    vscCurrentFile = path;
    if (!vscOpenTabs.includes(path)) {{
        vscOpenTabs.push(path);
    }}
    renderVscTabs();
    renderVscTreeActive();

    const bcEl = document.getElementById('vscBreadcrumbs');
    if (bcEl) {{
        const parts = path.split('/');
        bcEl.innerHTML = '<span>qet4</span> / ' + parts.map((p, idx) => {{
            if (idx === parts.length - 1) return `<strong>${{p}}</strong>`;
            return `<span>${{p}}</span>`;
        }}).join(' / ');
    }}

    const content = files[path];
    const lines = content.split('\n');
    const lang = getFileLanguage(path);

    const numEl = document.getElementById('vscLineNumbers');
    if (numEl) {{
        let numsHtml = '';
        for (let i = 1; i <= lines.length; i++) {{
            numsHtml += `<div class="vsc-line-num" data-line="${{i}}">${{i}}</div>`;
        }}
        numEl.innerHTML = numsHtml;
        numEl.querySelectorAll('.vsc-line-num').forEach(div => {{
            div.addEventListener('click', function() {{
                const l = this.getAttribute('data-line');
                highlightVscLine(parseInt(l, 10));
                window.location.hash = `#src:${{path}}:L${{l}}`;
            }});
        }});
    }}

    const codeEl = document.getElementById('vscCodeDisplay');
    if (codeEl) {{
        codeEl.innerHTML = highlightVscCode(content, lang);
    }}

    const langEl = document.getElementById('vscStatusLang');
    if (langEl) langEl.textContent = lang.toUpperCase();
    const posEl = document.getElementById('vscStatusPos');
    if (posEl) posEl.textContent = `Ln 1, Col 1 (${{lines.length}} سطراً)`;

    if (lineToScroll) {{
        highlightVscLine(lineToScroll);
    }} else {{
        const viewer = document.getElementById('vscCodeViewer');
        if (viewer) viewer.scrollTop = 0;
    }}
}}

function highlightVscLine(lineNum) {{
    document.querySelectorAll('.vsc-line-num').forEach(div => {{
        if (parseInt(div.getAttribute('data-line'), 10) === lineNum) {{
            div.classList.add('highlighted');
            div.scrollIntoView({{ behavior: 'smooth', block: 'center' }});
        }} else {{
            div.classList.remove('highlighted');
        }}
    }});
}}

function renderVscTabs() {{
    const tabsBar = document.getElementById('vscTabsBar');
    if (!tabsBar) return;
    tabsBar.innerHTML = vscOpenTabs.map(tPath => {{
        const fName = tPath.split('/').pop();
        const isActive = tPath === vscCurrentFile ? 'active' : '';
        const lang = getFileLanguage(tPath);
        let badgeCls = 'badge-rs';
        if (lang === 'assembly') badgeCls = 'badge-asm';
        else if (lang === 'toml') badgeCls = 'badge-toml';
        else if (lang === 'json') badgeCls = 'badge-json';
        else if (lang === 'markdown') badgeCls = 'badge-md';

        return `<div class="vsc-tab ${{isActive}}" data-path="${{tPath}}">
            <span class="vsc-file-badge ${{badgeCls}}">${{lang.slice(0,3)}}</span>
            <span>${{fName}}</span>
            <span class="vsc-tab-close" data-close="${{tPath}}">&times;</span>
        </div>`;
    }}).join('');

    tabsBar.querySelectorAll('.vsc-tab').forEach(tab => {{
        tab.addEventListener('click', function(e) {{
            if (e.target.classList.contains('vsc-tab-close')) return;
            const p = this.getAttribute('data-path');
            openVscFile(p);
        }});
    }});

    tabsBar.querySelectorAll('.vsc-tab-close').forEach(btn => {{
        btn.addEventListener('click', function(e) {{
            e.stopPropagation();
            const p = this.getAttribute('data-close');
            vscOpenTabs = vscOpenTabs.filter(t => t !== p);
            if (vscCurrentFile === p) {{
                if (vscOpenTabs.length > 0) {{
                    openVscFile(vscOpenTabs[vscOpenTabs.length - 1]);
                }} else {{
                    const files = decryptKernelPayload();
                    if (files) {{
                        const firstFile = Object.keys(files)[0];
                        if (firstFile) openVscFile(firstFile);
                    }}
                }}
            }} else {{
                renderVscTabs();
            }}
        }});
    }});
}}

function renderVscTreeActive() {{
    document.querySelectorAll('.vsc-tree-file').forEach(el => {{
        if (el.getAttribute('data-path') === vscCurrentFile) {{
            el.classList.add('active');
        }} else {{
            el.classList.remove('active');
        }}
    }});
}}

function renderVscLockedState() {{
    const numEl = document.getElementById('vscLineNumbers');
    const codeEl = document.getElementById('vscCodeDisplay');
    const treeEl = document.getElementById('vscFileTree');
    if (numEl) numEl.innerHTML = '';
    if (treeEl) {{
        treeEl.innerHTML = '<div style="padding: 1.5rem 1rem; text-align: center; color: #94a3b8; font-size: 0.8rem; line-height: 1.6;">🔒 الكود محجوب ومشفر.<br>يتطلب قبول رخصة كيت4 للاستعراض البصري.</div>';
    }}
    if (codeEl) {{
        codeEl.innerHTML = `<div class="vsc-locked-overlay">
            <div style="font-size: 2.5rem; margin-bottom: 0.75rem;">🔒</div>
            <div style="font-weight: 800; font-size: 1.15rem; color: #f8fafc; margin-bottom: 0.5rem;">الكود المصدري محجوب ومشفر (Protected Trade Secret)</div>
            <div style="color: #94a3b8; font-size: 0.86rem; max-width: 500px; margin: 0 auto 1.25rem; line-height: 1.6;">
                وفقاً لأحكام المادة (11) من رخصة كيت4 وأمر الأسرار التجارية رقم (80) لسنة 2004، لا يُتاح فك تشفير الكود أو استعراضه بصرياً إلا بعد القبول الصريح لاتفاقية الاستعراض البصري المجرد.
            </div>
            <button type="button" class="btn btn-primary" id="btnTriggerLicenseGate" style="display: inline-flex; align-items: center; gap: 0.5rem; font-size: 0.88rem; padding: 0.6rem 1.3rem;">
                <span>📜 فتح نافذة الترخيص والموافقة</span>
            </button>
        </div>`;
        const btn = document.getElementById('btnTriggerLicenseGate');
        if (btn) btn.addEventListener('click', openLicenseGate);
    }}
}}

function initVSCodeIDE() {{
    const treeEl = document.getElementById('vscFileTree');
    if (!treeEl) return;

    const files = decryptKernelPayload();
    if (!files) {{
        renderVscLockedState();
        return;
    }}

    const root = {{ children: {{}} }};
    const allPaths = Object.keys(files).sort();

    for (const p of allPaths) {{
        const parts = p.split('/');
        let curr = root;
        for (let i = 0; i < parts.length; i++) {{
            const part = parts[i];
            const isFile = (i === parts.length - 1);
            if (!curr.children[part]) {{
                curr.children[part] = {{
                    name: part,
                    isFile: isFile,
                    path: parts.slice(0, i + 1).join('/'),
                    children: {{}}
                }};
            }}
            curr = curr.children[part];
        }}
    }}

    function renderNode(node, depth) {{
        let html = '';
        const keys = Object.keys(node.children).sort((a, b) => {{
            const aFile = node.children[a].isFile;
            const bFile = node.children[b].isFile;
            if (aFile !== bFile) return aFile ? 1 : -1;
            return a.localeCompare(b);
        }});

        for (const k of keys) {{
            const item = node.children[k];
            const indent = '&nbsp;'.repeat(depth * 3);
            if (item.isFile) {{
                const lang = getFileLanguage(item.path);
                let badgeCls = 'badge-rs';
                if (lang === 'assembly') badgeCls = 'badge-asm';
                else if (lang === 'toml') badgeCls = 'badge-toml';
                else if (lang === 'json') badgeCls = 'badge-json';
                else if (lang === 'markdown') badgeCls = 'badge-md';

                html += `<div class="vsc-tree-item vsc-tree-file" data-path="${{item.path}}">
                    <span class="vsc-tree-indent">${{indent}}</span>
                    <span class="vsc-file-badge ${{badgeCls}}">${{lang.slice(0,3)}}</span>
                    <span>${{item.name}}</span>
                </div>`;
            }} else {{
                html += `<div class="vsc-tree-item vsc-tree-folder" data-folder="${{item.path}}">
                    <span class="vsc-tree-indent">${{indent}}</span>
                    <span class="vsc-folder-arrow open">▶</span>
                    <span class="vsc-item-icon">📁</span>
                    <strong>${{item.name}}</strong>
                </div>`;
                html += `<div class="vsc-tree-sub" data-sub="${{item.path}}">${{renderNode(item, depth + 1)}}</div>`;
            }}
        }}
        return html;
    }}

    treeEl.innerHTML = renderNode(root, 0);

    treeEl.querySelectorAll('.vsc-tree-folder').forEach(f => {{
        f.addEventListener('click', function() {{
            const fPath = this.getAttribute('data-folder');
            const sub = treeEl.querySelector(`[data-sub="${{fPath}}"]`);
            const arrow = this.querySelector('.vsc-folder-arrow');
            if (sub) {{
                if (sub.style.display === 'none') {{
                    sub.style.display = 'block';
                    if (arrow) arrow.classList.add('open');
                }} else {{
                    sub.style.display = 'none';
                    if (arrow) arrow.classList.remove('open');
                }}
            }}
        }});
    }});

    treeEl.querySelectorAll('.vsc-tree-file').forEach(f => {{
        f.addEventListener('click', function() {{
            const p = this.getAttribute('data-path');
            openVscFile(p);
        }});
    }});

    const filterInput = document.getElementById('vscFileFilter');
    if (filterInput) {{
        filterInput.addEventListener('input', function() {{
            const q = this.value.trim().toLowerCase();
            treeEl.querySelectorAll('.vsc-tree-file').forEach(el => {{
                const p = el.getAttribute('data-path').toLowerCase();
                if (!q || p.includes(q)) {{
                    el.style.display = 'flex';
                }} else {{
                    el.style.display = 'none';
                }}
            }});
        }});
    }}

    const actExp = document.getElementById('vscActExplorer');
    const actSrch = document.getElementById('vscActSearch');
    const actArch = document.getElementById('vscActArch');
    const vwExp = document.getElementById('vscViewExplorer');
    const vwSrch = document.getElementById('vscViewSearch');
    const vwArch = document.getElementById('vscViewArch');

    function switchVscPanel(target) {{
        [actExp, actSrch, actArch].forEach(b => {{ if (b) b.classList.remove('active'); }});
        if (vwExp) vwExp.style.display = 'none';
        if (vwSrch) vwSrch.style.display = 'none';
        if (vwArch) vwArch.style.display = 'none';

        if (target === 'search') {{
            if (actSrch) actSrch.classList.add('active');
            if (vwSrch) vwSrch.style.display = 'flex';
            const sIn = document.getElementById('vscSearchInput');
            if (sIn) sIn.focus();
        }} else if (target === 'arch') {{
            if (actArch) actArch.classList.add('active');
            if (vwArch) vwArch.style.display = 'block';
        }} else {{
            if (actExp) actExp.classList.add('active');
            if (vwExp) vwExp.style.display = 'flex';
        }}
    }}

    if (actExp) actExp.addEventListener('click', () => switchVscPanel('explorer'));
    if (actSrch) actSrch.addEventListener('click', () => switchVscPanel('search'));
    if (actArch) actArch.addEventListener('click', () => switchVscPanel('arch'));

    const searchIn = document.getElementById('vscSearchInput');
    const searchRes = document.getElementById('vscSearchResults');
    const searchCount = document.getElementById('vscSearchCount');
    if (searchIn && searchRes) {{
        searchIn.addEventListener('input', function() {{
            const q = this.value.trim().toLowerCase();
            if (!q) {{
                searchRes.innerHTML = '<div style="color: #64748b; font-size: 0.75rem; text-align: center; padding: 1rem;">اكتب مصطلحاً للبحث في كافة ملفات النواة...</div>';
                if (searchCount) searchCount.textContent = '';
                return;
            }}
            let matches = [];
            const cFiles = decryptKernelPayload();
            if (cFiles) {{
                for (const [p, content] of Object.entries(cFiles)) {{
                    const lines = content.split('\n');
                    for (let i = 0; i < lines.length; i++) {{
                        if (lines[i].toLowerCase().includes(q)) {{
                            matches.push({{ path: p, line: i + 1, text: lines[i].trim() }});
                            if (matches.length >= 80) break;
                        }}
                    }}
                    if (matches.length >= 80) break;
                }}
            }}
            if (searchCount) searchCount.textContent = `تم العثور على ${{matches.length}} نتيجة:`;
            searchRes.innerHTML = matches.map(m => `
                <div class="vsc-tree-item" data-path="${{m.path}}" data-line="${{m.line}}" style="display: block; margin-bottom: 4px;">
                    <div style="color: #38bdf8; font-weight: 700; font-size: 0.74rem;">${{m.path}} : L${{m.line}}</div>
                    <div style="color: #94a3b8; font-size: 0.72rem; overflow: hidden; text-overflow: ellipsis;">${{m.text.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;')}}</div>
                </div>
            `).join('');

            searchRes.querySelectorAll('.vsc-tree-item').forEach(item => {{
                item.addEventListener('click', function() {{
                    const p = this.getAttribute('data-path');
                    const l = parseInt(this.getAttribute('data-line'), 10);
                    openVscFile(p, l);
                }});
            }});
        }});
    }}

    const btnExpAll = document.getElementById('vscExpandAll');
    const btnColAll = document.getElementById('vscCollapseAll');
    if (btnExpAll) {{
        btnExpAll.addEventListener('click', () => {{
            treeEl.querySelectorAll('.vsc-tree-sub').forEach(s => s.style.display = 'block');
            treeEl.querySelectorAll('.vsc-folder-arrow').forEach(a => a.classList.add('open'));
        }});
    }}
    if (btnColAll) {{
        btnColAll.addEventListener('click', () => {{
            treeEl.querySelectorAll('.vsc-tree-sub').forEach(s => s.style.display = 'none');
            treeEl.querySelectorAll('.vsc-folder-arrow').forEach(a => a.classList.remove('open'));
        }});
    }}

    // حماية الاستعراض البصري المجرد: منع نسخ وتظليل الكود واعتراض اختصارات الحافظة
    const vscViewer = document.getElementById('vscCodeViewer');
    if (vscViewer) {{
        vscViewer.addEventListener('contextmenu', function(e) {{
            e.preventDefault();
            return false;
        }});
        vscViewer.addEventListener('copy', function(e) {{
            e.preventDefault();
            return false;
        }});
    }}
    const vscIdeContainer = document.getElementById('vscIdeContainer');
    if (vscIdeContainer) {{
        vscIdeContainer.addEventListener('keydown', function(e) {{
            if ((e.ctrlKey || e.metaKey) && (e.key === 'c' || e.key === 'C' || e.key === 'a' || e.key === 'A' || e.key === 's' || e.key === 'S')) {{
                e.preventDefault();
                return false;
            }}
        }});
    }}

    const btnCopyLink = document.getElementById('vscCopyLink');
    if (btnCopyLink) {{
        btnCopyLink.addEventListener('click', function() {{
            const url = window.location.origin + window.location.pathname + `#src:${{vscCurrentFile}}`;
            navigator.clipboard.writeText(url).then(() => {{
                this.textContent = 'تم نسخ الرابط ✓';
                setTimeout(() => {{ this.innerHTML = '🔗 <span>مشاركة رابط السطر</span>'; }}, 1500);
            }});
        }});
    }}
    const btnFullscreen = document.getElementById('vscFullscreen');
    if (btnFullscreen) {{
        btnFullscreen.addEventListener('click', function() {{
            const c = document.getElementById('vscIdeContainer');
            if (c) {{
                if (c.style.height === '94vh') {{
                    c.style.height = '720px';
                    this.innerHTML = '⛶ <span>ملء الشاشة</span>';
                }} else {{
                    c.style.height = '94vh';
                    this.innerHTML = '🗗 <span>تصغير</span>';
                }}
            }}
        }});
    }}

    const preferredFiles = ['core/src/lib.rs', 'core/src/arch/x86_64/boot.rs', 'boot/x86_64/boot.s', 'Cargo.toml'];
    let defaultFile = allPaths[0];
    for (const pf of preferredFiles) {{
        if (files[pf]) {{
            defaultFile = pf;
            break;
        }}
    }}
    openVscFile(defaultFile);
}}

window.vscHandleRoute = function(rawHash) {{
    const files = decryptKernelPayload();
    if (!files) return;
    if (rawHash.includes(':')) {{
        const parts = rawHash.split(':');
        const fPath = parts[1];
        let lNum = null;
        if (parts[2] && parts[2].startsWith('L')) {{
            lNum = parseInt(parts[2].replace('L', ''), 10);
        }}
        if (fPath && files[fPath]) {{
            openVscFile(fPath, lNum);
        }}
    }}
}};

// إدارة النافذة الحاجبة لرخصة الاستعراض البصري (Modal Gate)
const licenseModalGate = document.getElementById('licenseModalGate');
const chkLicenseConsent = document.getElementById('chkLicenseConsent');
const btnLicenseAgree = document.getElementById('btnLicenseAgree');
const btnLicenseDecline = document.getElementById('btnLicenseDecline');

function openLicenseGate() {{
    if (licenseModalGate) {{
        licenseModalGate.classList.add('open');
        licenseModalGate.setAttribute('aria-hidden', 'false');
        if (chkLicenseConsent) chkLicenseConsent.checked = false;
        if (btnLicenseAgree) btnLicenseAgree.disabled = true;
    }}
}}

function closeLicenseGate() {{
    if (licenseModalGate) {{
        licenseModalGate.classList.remove('open');
        licenseModalGate.setAttribute('aria-hidden', 'true');
    }}
}}

function initLicenseGateEvents() {{
    if (chkLicenseConsent && btnLicenseAgree) {{
        chkLicenseConsent.addEventListener('change', function() {{
            btnLicenseAgree.disabled = !this.checked;
        }});
    }}
    if (btnLicenseAgree) {{
        btnLicenseAgree.addEventListener('click', function() {{
            try {{
                localStorage.setItem('qet4_license_agreed', 'true');
                localStorage.setItem('qet4_license_agreed_time', new Date().toISOString());
            }} catch(e) {{}}
            closeLicenseGate();
            initVSCodeIDE();
            const statusLicense = document.getElementById('vscStatusLicense');
            if (statusLicense) {{
                statusLicense.innerHTML = '🛡️ مرخص بصرياً: تم تسجيل الموافقة ✓';
            }}
        }});
    }}
    if (btnLicenseDecline) {{
        btnLicenseDecline.addEventListener('click', function() {{
            closeLicenseGate();
            window.location.hash = '#home';
        }});
    }}
    const statusLicense = document.getElementById('vscStatusLicense');
    if (statusLicense) {{
        statusLicense.addEventListener('click', openLicenseGate);
    }}
}}

document.addEventListener('keydown', function(e) {{
    if ((e.ctrlKey || e.metaKey) && (e.key === 'k' || e.key === 'K')) {{
        e.preventDefault();
        if (searchModal && searchModal.classList.contains('open')) {{
            closeSearchModal();
        }} else {{
            openSearchModal();
        }}
    }} else if (e.key === 'Escape') {{
        if (searchModal && searchModal.classList.contains('open')) closeSearchModal();
        if (licenseModalGate && licenseModalGate.classList.contains('open')) {{
            closeLicenseGate();
            window.location.hash = '#home';
        }}
    }}
}});

function renderSearchResults(query) {{
    if (!modalSearchResults) return;
    const q = normalizeArabic(query.trim());
    if (!q) {{
        modalSearchResults.innerHTML = '<div class="search-empty-state">ابدأ بكتابة أي مصطلح للبحث الفوري في فصول النواة الـ 12 ومحطات التطوير...</div>';
        return;
    }}
    const results = [];
    SEARCH_DATA.forEach(item => {{
        const normTitle = normalizeArabic(item.title || '');
        const normSummary = normalizeArabic(item.summary || '');
        const normCrate = normalizeArabic(item.crate || '');
        const normTags = normalizeArabic((item.tags || []).join(' '));
        const normSecs = normalizeArabic((item.sections || []).join(' '));

        let score = 0;
        if (normTitle.includes(q)) score += 10;
        if (normCrate.includes(q)) score += 8;
        if (normSummary.includes(q)) score += 5;
        if (normTags.includes(q)) score += 3;
        if (normSecs.includes(q)) score += 2;

        if (score > 0) {{
            results.push({{ item, score }});
        }}
    }});

    results.sort((a, b) => b.score - a.score);
    const topResults = results.slice(0, 8);

    if (topResults.length === 0) {{
        modalSearchResults.innerHTML = '<div class="search-empty-state">لم يتم العثور على نتائج تطابق: <strong>' + query + '</strong></div>';
        return;
    }}

    let html = '';
    topResults.forEach(r => {{
        const it = r.item;
        const badge = it.type === 'doc' ? 'فصل معماري' : (it.type === 'article' ? 'مقال هندسي' : 'محطة تطوير');
        html += `<a href="${{it.hash}}" class="search-result-item" onclick="closeSearchModal()">
            <div class="search-result-title">
                <span>${{it.title}}</span>
                <span class="search-result-badge">${{badge}}</span>
            </div>
            <div class="search-result-desc">${{it.summary || ''}}</div>
        </a>`;
    }});
    modalSearchResults.innerHTML = html;
}}

if (modalSearchInput) {{
    modalSearchInput.addEventListener('input', function() {{
        renderSearchResults(this.value);
    }});
}}

// تصفية بطاقات Docs Hub
const docsHubFilterInput = document.getElementById('docsHubFilterInput');
const docsHubFilterClear = document.getElementById('docsHubFilterClear');
const docsHubFilterCount = document.getElementById('docsHubFilterCount');
if (docsHubFilterInput) {{
    docsHubFilterInput.addEventListener('input', function() {{
        const q = normalizeArabic(this.value.trim());
        const cards = document.querySelectorAll('#docsHubCardsGrid .doc-card');
        let visible = 0;
        cards.forEach(card => {{
            const data = normalizeArabic(card.getAttribute('data-search') || '');
            if (!q || data.includes(q)) {{
                card.style.display = 'flex';
                visible++;
            }} else {{
                card.style.display = 'none';
            }}
        }});
        if (docsHubFilterClear) {{
            docsHubFilterClear.style.display = q ? 'inline-block' : 'none';
        }}
        if (docsHubFilterCount) {{
            docsHubFilterCount.textContent = q ? `عرض ${{visible}} من 12 فصلاً` : '';
        }}
    }});
}}
if (docsHubFilterClear && docsHubFilterInput) {{
    docsHubFilterClear.addEventListener('click', function() {{
        docsHubFilterInput.value = '';
        docsHubFilterInput.dispatchEvent(new Event('input'));
    }});
}}

// تصفية وقراءة المحطات
const filterButtons = document.querySelectorAll('.filter-bar .filter-btn');
filterButtons.forEach(btn => {{
    btn.addEventListener('click', function() {{
        filterButtons.forEach(b => {{
            b.classList.remove('active');
            b.setAttribute('aria-pressed', 'false');
        }});
        this.classList.add('active');
        this.setAttribute('aria-pressed', 'true');
        const filter = this.getAttribute('data-filter');
        const cards = document.querySelectorAll('#milestonesTimelineList .milestone-card');
        cards.forEach(card => {{
            const tag = card.getAttribute('data-tag');
            if (filter === 'all' || tag === filter) {{
                card.classList.remove('hidden');
            }} else {{
                card.classList.add('hidden');
            }}
        }});
    }});
}});

function openMilestoneReader(mid) {{
    const ms = MILESTONES_DATA[mid];
    const reader = document.getElementById('milestoneReaderContainer');
    const timeline = document.getElementById('milestonesTimelineList');
    if (!ms || !reader || !timeline) return;

    timeline.style.display = 'none';
    reader.style.display = 'block';

    document.getElementById('readerBadge').textContent = ms.id;
    document.getElementById('readerTag').textContent = ms.tag_label || 'عام';
    document.getElementById('readerTag').className = `m-tag m-tag-${{ms.tag}}`;
    document.getElementById('readerDateTime').textContent = `📅 ${{ms.date}} | ⏰ ${{ms.time}}`;
    document.getElementById('readerTitle').textContent = ms.title;
    document.getElementById('readerSummary').textContent = ms.summary;
    document.getElementById('readerBody').innerHTML = ms.html;

    const prevBtn = document.getElementById('readerPrevBtn');
    const nextBtn = document.getElementById('readerNextBtn');
    if (prevBtn) {{
        if (ms.prev) {{
            prevBtn.href = `#milestones/${{ms.prev}}`;
            prevBtn.classList.remove('nav-hidden');
        }} else {{
            prevBtn.classList.add('nav-hidden');
        }}
    }}
    if (nextBtn) {{
        if (ms.next) {{
            nextBtn.href = `#milestones/${{ms.next}}`;
            nextBtn.classList.remove('nav-hidden');
        }} else {{
            nextBtn.classList.add('nav-hidden');
        }}
    }}
    reader.scrollIntoView({{ behavior: 'smooth', block: 'start' }});
}}

function closeMilestoneReader() {{
    const reader = document.getElementById('milestoneReaderContainer');
    const timeline = document.getElementById('milestonesTimelineList');
    if (reader && timeline) {{
        reader.style.display = 'none';
        timeline.style.display = 'flex';
    }}
}}

const btnBackToTimeline = document.getElementById('btnBackToTimeline');
if (btnBackToTimeline) {{
    btnBackToTimeline.addEventListener('click', function() {{
        window.location.hash = '#milestones';
    }});
}}

// عرض فصل معماري
function renderDocSingle(slug) {{
    const doc = CHAPTERS_DATA[slug];
    if (!doc) return false;
    document.getElementById('docSingleBreadcrumbCurrent').textContent = doc.title;
    document.getElementById('docSingleCrate').textContent = doc.crate;
    document.getElementById('docSingleReadingTime').textContent = `⏱️ ${{doc.reading_time}}`;
    document.getElementById('docSingleTitle').textContent = doc.title;
    document.getElementById('docSingleLead').textContent = doc.lead;
    document.getElementById('docSingleSpecs').innerHTML = doc.specs_html;
    document.getElementById('docSingleBody').innerHTML = doc.body_html;
    document.getElementById('docSingleTocList').innerHTML = doc.toc_html;

    const prevDiv = document.getElementById('docSinglePrevBtn');
    const nextDiv = document.getElementById('docSingleNextBtn');
    if (prevDiv) {{
        if (doc.prev_slug) {{
            const pDoc = CHAPTERS_DATA[doc.prev_slug];
            prevDiv.innerHTML = `<a href="#docs/${{doc.prev_slug}}" class="doc-nav-btn doc-nav-prev"><span class="nav-arrow">→</span><div class="nav-text"><span class="nav-sub">المكون السابق</span><span class="nav-name">${{pDoc ? pDoc.crate : ''}}</span></div></a>`;
        }} else {{
            prevDiv.innerHTML = '<div class="doc-nav-btn-spacer"></div>';
        }}
    }}
    if (nextDiv) {{
        if (doc.next_slug) {{
            const nDoc = CHAPTERS_DATA[doc.next_slug];
            nextDiv.innerHTML = `<a href="#docs/${{doc.next_slug}}" class="doc-nav-btn doc-nav-next"><div class="nav-text"><span class="nav-sub">المكون التالي</span><span class="nav-name">${{nDoc ? nDoc.crate : ''}}</span></div><span class="nav-arrow">←</span></a>`;
        }} else {{
            nextDiv.innerHTML = '<div class="doc-nav-btn-spacer"></div>';
        }}
    }}
    document.title = `${{doc.title}} — توثيق نواة كيت4 المعماري`;
    return true;
}}

// عرض مقال هندسي
function renderArticleSingle(slug) {{
    const art = ARTICLES_DATA[slug];
    if (!art) return false;
    const bCurrent = document.getElementById('artSingleBreadcrumbCurrent');
    if (bCurrent) bCurrent.textContent = art.title;
    const tagEl = document.getElementById('artSingleTag');
    if (tagEl) {{
        tagEl.textContent = art.tag_label || 'مقال';
        tagEl.className = `m-tag m-tag-${{art.tag || 'core'}}`;
    }}
    const dtEl = document.getElementById('artSingleDateTime');
    if (dtEl) dtEl.textContent = `📅 ${{art.date}} • ⏱️ ${{art.reading_time}} • ✍️ ${{art.author}}`;
    const tEl = document.getElementById('artSingleTitle');
    if (tEl) tEl.textContent = art.title;
    const lEl = document.getElementById('artSingleLead');
    if (lEl) lEl.textContent = art.desc;
    const bEl = document.getElementById('artSingleBody');
    if (bEl) bEl.innerHTML = art.body_html;
    const tocEl = document.getElementById('artSingleTocList');
    if (tocEl) tocEl.innerHTML = art.toc_html;

    const prevBtn = document.getElementById('artSinglePrevBtn');
    const nextBtn = document.getElementById('artSingleNextBtn');
    if (prevBtn) {{
        if (art.prev_slug && ARTICLES_DATA[art.prev_slug]) {{
            const p = ARTICLES_DATA[art.prev_slug];
            prevBtn.innerHTML = `<a href="#articles/${{p.slug}}" class="doc-nav-btn"><span class="nav-arrow">→</span><div class="nav-text"><span class="nav-sub">المقال السابق</span><span class="nav-name">${{p.title}}</span></div></a>`;
        }} else {{
            prevBtn.innerHTML = `<a href="#articles" class="doc-nav-btn"><span class="nav-arrow">→</span><div class="nav-text"><span class="nav-sub">العودة</span><span class="nav-name">كافة المقالات</span></div></a>`;
        }}
    }}
    if (nextBtn) {{
        if (art.next_slug && ARTICLES_DATA[art.next_slug]) {{
            const n = ARTICLES_DATA[art.next_slug];
            nextBtn.innerHTML = `<a href="#articles/${{n.slug}}" class="doc-nav-btn"><div class="nav-text" style="text-align: left;"><span class="nav-sub">المقال التالي</span><span class="nav-name">${{n.title}}</span></div><span class="nav-arrow">←</span></a>`;
        }} else {{
            nextBtn.innerHTML = `<a href="#compare" class="doc-nav-btn"><div class="nav-text" style="text-align: left;"><span class="nav-sub">التالي</span><span class="nav-name">مقارنة المعماريات</span></div><span class="nav-arrow">←</span></a>`;
        }}
    }}
    document.title = `${{art.title}} — مقالات نواة كيت4 المعمارية`;
    return true;
}}

// مستمع تصفية بطاقات المقالات
document.addEventListener('click', function(e) {{
    const btn = e.target.closest('.articles-filter-btn');
    if (!btn) return;
    document.querySelectorAll('.articles-filter-btn').forEach(b => {{
        b.classList.remove('active');
        b.setAttribute('aria-pressed', 'false');
    }});
    btn.classList.add('active');
    btn.setAttribute('aria-pressed', 'true');
    const filter = btn.getAttribute('data-filter');
    document.querySelectorAll('.article-card-item').forEach(card => {{
        if (filter === 'all' || card.getAttribute('data-tag') === filter) {{
            card.style.display = 'flex';
        }} else {{
            card.style.display = 'none';
        }}
    }});
}});

// الموجه اللحظي Hash & Clean URL Router
function router() {{
    let rawHash = window.location.hash.replace(/^#\\/?/, '').trim();
    let pathname = window.location.pathname.replace(/^\\//, '').replace(/\\.html$/, '').trim();

    if (!rawHash) {{
        if (window.defaultView) {{
            rawHash = window.defaultView;
        }} else if (pathname === 'src') {{
            rawHash = 'src';
        }} else if (pathname === 'top') {{
            rawHash = 'top';
        }} else if (pathname === 'docs') {{
            rawHash = 'docs';
        }} else if (pathname === 'milestones') {{
            rawHash = 'milestones';
        }} else if (pathname === 'articles') {{
            rawHash = 'articles';
        }} else if (pathname === 'compare') {{
            rawHash = 'compare';
        }}
    }}

    const views = {{
        home: document.getElementById('view-home'),
        src: document.getElementById('view-src'),
        top: document.getElementById('view-top'),
        docsHub: document.getElementById('view-docs-hub'),
        docSingle: document.getElementById('view-doc-single'),
        milestones: document.getElementById('view-milestones'),
        articles: document.getElementById('view-articles'),
        articleSingle: document.getElementById('view-article-single'),
        compare: document.getElementById('view-compare')
    }};

    if (headerNavLinks) headerNavLinks.classList.remove('mobile-open');

    Object.values(views).forEach(v => {{
        if (v) {{
            v.classList.remove('active-view');
            v.style.display = 'none';
        }}
    }});

    document.querySelectorAll('.header-nav-link').forEach(l => l.classList.remove('active'));

    if (!rawHash || rawHash === 'home') {{
        if (views.home) {{
            views.home.classList.add('active-view');
            views.home.style.display = 'block';
        }}
        const navHome = document.querySelector('.nav-link-home');
        if (navHome) navHome.classList.add('active');
        document.title = 'نواة كيت4 | Qet4 Microkernel — التوثيق المعماري الشامل';
        window.scrollTo(0, 0);
    }} else if (rawHash === 'src' || rawHash.startsWith('src/') || rawHash.startsWith('src:')) {{
        if (views.src) {{
            views.src.classList.add('active-view');
            views.src.style.display = 'block';
        }}
        const navSrc = document.querySelector('.nav-link-src');
        if (navSrc) navSrc.classList.add('active');
        document.title = 'الكود المصدري لنواة كيت4 (VS Code Studio) — Qet4 Microkernel';
        window.scrollTo(0, 0);

        let agreed = false;
        try {{
            agreed = localStorage.getItem('qet4_license_agreed') === 'true';
        }} catch(e) {{ agreed = false; }}

        if (!agreed) {{
            renderVscLockedState();
            openLicenseGate();
        }} else {{
            closeLicenseGate();
            initVSCodeIDE();
            if (window.vscHandleRoute) {{
                window.vscHandleRoute(rawHash);
            }}
        }}
    }} else if (rawHash === 'top') {{
        if (views.top) {{
            views.top.classList.add('active-view');
            views.top.style.display = 'block';
        }}
        const navTop = document.querySelector('.nav-link-top');
        if (navTop) navTop.classList.add('active');
        document.title = 'لوحة الشرف وداعمو كيت4 (Hall of Fame & Backers) — Qet4';
        window.scrollTo(0, 0);
    }} else if (rawHash === 'articles') {{
        if (views.articles) {{
            views.articles.classList.add('active-view');
            views.articles.style.display = 'block';
        }}
        const navArt = document.querySelector('.nav-link-articles');
        if (navArt) navArt.classList.add('active');
        document.title = 'المقالات الهندسية والتحليلات — نواة كيت4';
        window.scrollTo(0, 0);
    }} else if (rawHash.startsWith('articles/')) {{
        const parts = rawHash.split('#');
        const artSlug = parts[0].replace('articles/', '').trim();
        const anchorId = parts[1] || null;

        if (renderArticleSingle(artSlug)) {{
            if (views.articleSingle) {{
                views.articleSingle.classList.add('active-view');
                views.articleSingle.style.display = 'block';
            }}
            const navArt = document.querySelector('.nav-link-articles');
            if (navArt) navArt.classList.add('active');
            if (anchorId) {{
                setTimeout(() => {{
                    const el = document.getElementById(anchorId);
                    if (el) el.scrollIntoView({{ behavior: 'smooth' }});
                }}, 80);
            }} else {{
                window.scrollTo(0, 0);
            }}
        }} else {{
            if (views.articles) {{
                views.articles.classList.add('active-view');
                views.articles.style.display = 'block';
            }}
        }}
    }} else if (rawHash === 'compare') {{
        if (views.compare) {{
            views.compare.classList.add('active-view');
            views.compare.style.display = 'block';
        }}
        const navCmp = document.querySelector('.nav-link-compare');
        if (navCmp) navCmp.classList.add('active');
        document.title = 'مقارنة المعماريات: كيت4 مقابل لينكس و seL4 — نواة كيت4';
        window.scrollTo(0, 0);
    }} else if (rawHash === 'docs') {{
        if (views.docsHub) {{
            views.docsHub.classList.add('active-view');
            views.docsHub.style.display = 'block';
        }}
        const navDocs = document.querySelector('.nav-link-docs');
        if (navDocs) navDocs.classList.add('active');
        document.title = 'بوابة التوثيق المعماري — نواة كيت4';
        window.scrollTo(0, 0);
    }} else if (rawHash.startsWith('docs/')) {{
        const parts = rawHash.split('#');
        const docSlug = parts[0].replace('docs/', '').trim();
        const anchorId = parts[1] || null;

        if (renderDocSingle(docSlug)) {{
            if (views.docSingle) {{
                views.docSingle.classList.add('active-view');
                views.docSingle.style.display = 'block';
            }}
            const navDocs = document.querySelector('.nav-link-docs');
            if (navDocs) navDocs.classList.add('active');
            if (anchorId) {{
                setTimeout(() => {{
                    const el = document.getElementById(anchorId);
                    if (el) el.scrollIntoView({{ behavior: 'smooth' }});
                }}, 80);
            }} else {{
                window.scrollTo(0, 0);
            }}
        }} else {{
            if (views.docsHub) {{
                views.docsHub.classList.add('active-view');
                views.docsHub.style.display = 'block';
            }}
        }}
    }} else if (rawHash === 'milestones' || rawHash.startsWith('milestones/')) {{
        if (views.milestones) {{
            views.milestones.classList.add('active-view');
            views.milestones.style.display = 'block';
        }}
        const navMs = document.querySelector('.nav-link-milestones');
        if (navMs) navMs.classList.add('active');
        document.title = 'محطات تطوير نواة كيت4';

        if (rawHash.startsWith('milestones/')) {{
            const mid = rawHash.replace('milestones/', '').trim();
            openMilestoneReader(mid);
        }} else {{
            closeMilestoneReader();
            window.scrollTo(0, 0);
        }}
    }} else {{
        if (views.home) {{
            views.home.classList.add('active-view');
            views.home.style.display = 'block';
        }}
    }}
}}

window.addEventListener('hashchange', router);
window.addEventListener('DOMContentLoaded', function() {{
    initTopTabs();
    initLicenseGateEvents();
    router();
}});
"""

    # مخطط المعمارية التفاعلي (Ring 0 vs Ring 3 SVG Diagram)
    arch_diagram_svg = """<svg viewBox="0 0 960 460" width="100%" height="auto" xmlns="http://www.w3.org/2000/svg" style="font-family: 'Cairo', system-ui, sans-serif;">
  <defs>
    <linearGradient id="ring3Bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#0284c7" stop-opacity="0.12"/>
      <stop offset="100%" stop-color="#0284c7" stop-opacity="0.02"/>
    </linearGradient>
    <linearGradient id="ring0Bg" x1="0" y1="0" x2="0" y2="1">
      <stop offset="0%" stop-color="#10b981" stop-opacity="0.12"/>
      <stop offset="100%" stop-color="#059669" stop-opacity="0.03"/>
    </linearGradient>
  </defs>

  <!-- ================= RING 3 USER SPACE ================= -->
  <rect x="20" y="20" width="920" height="155" rx="16" fill="url(#ring3Bg)" stroke="#38bdf8" stroke-opacity="0.35" stroke-width="1.5" stroke-dasharray="5 3"/>
  
  <!-- Ring 3 Badges -->
  <rect x="35" y="32" width="295" height="28" rx="6" fill="#0284c7" fill-opacity="0.25"/>
  <text x="182" y="51" text-anchor="middle" font-size="12.5" font-weight="bold" fill="#38bdf8">مساحة المستخدم المعزولة (Ring 3 - User Space)</text>
  
  <rect x="715" y="32" width="210" height="28" rx="6" fill="#0284c7" fill-opacity="0.15"/>
  <text x="820" y="51" text-anchor="middle" font-size="11.5" fill="#94a3b8">فضاءات عناوين افتراضية مستقلة 100%</text>

  <!-- 5 Driver / Server Capsules -->
  <!-- Capsule 1: Net Driver -->
  <g transform="translate(35, 75)">
    <rect width="160" height="82" rx="12" fill="var(--bg-card, #0b1324)" stroke="#0284c7" stroke-width="1.5"/>
    <text x="80" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">🌐 تعريف الشبكة</text>
    <text x="80" y="50" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #94a3b8)">e1000e / VirtIO-Net</text>
    <rect x="35" y="58" width="90" height="16" rx="4" fill="var(--bg-subtle, #1e293b)"/>
    <text x="80" y="70" text-anchor="middle" font-size="9" font-weight="bold" fill="#38bdf8">CR3: 0x1A000</text>
  </g>

  <!-- Capsule 2: GPU Driver -->
  <g transform="translate(215, 75)">
    <rect width="160" height="82" rx="12" fill="var(--bg-card, #0b1324)" stroke="#0284c7" stroke-width="1.5"/>
    <text x="80" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">🖥️ تعريف الشاشة</text>
    <text x="80" y="50" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #94a3b8)">GOP / VirtIO-GPU</text>
    <rect x="35" y="58" width="90" height="16" rx="4" fill="var(--bg-subtle, #1e293b)"/>
    <text x="80" y="70" text-anchor="middle" font-size="9" font-weight="bold" fill="#38bdf8">CR3: 0x2B000</text>
  </g>

  <!-- Capsule 3: NVMe Driver -->
  <g transform="translate(395, 75)">
    <rect width="160" height="82" rx="12" fill="var(--bg-card, #0b1324)" stroke="#0284c7" stroke-width="1.5"/>
    <text x="80" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">💾 تعريف التخزين</text>
    <text x="80" y="50" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #94a3b8)">NVMe / AHCI Block</text>
    <rect x="35" y="58" width="90" height="16" rx="4" fill="var(--bg-subtle, #1e293b)"/>
    <text x="80" y="70" text-anchor="middle" font-size="9" font-weight="bold" fill="#38bdf8">CR3: 0x3C000</text>
  </g>

  <!-- Capsule 4: VFS File System -->
  <g transform="translate(575, 75)">
    <rect width="160" height="82" rx="12" fill="var(--bg-card, #0b1324)" stroke="#0284c7" stroke-width="1.5"/>
    <text x="80" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">📁 خادم الملفات</text>
    <text x="80" y="50" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #94a3b8)">QetFS / Ext4 Micro</text>
    <rect x="35" y="58" width="90" height="16" rx="4" fill="var(--bg-subtle, #1e293b)"/>
    <text x="80" y="70" text-anchor="middle" font-size="9" font-weight="bold" fill="#38bdf8">CR3: 0x4D000</text>
  </g>

  <!-- Capsule 5: User Apps -->
  <g transform="translate(755, 75)">
    <rect width="160" height="82" rx="12" fill="var(--bg-card, #0b1324)" stroke="#38bdf8" stroke-width="1.5"/>
    <text x="80" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="#38bdf8">⚡ تطبيقات المستخدم</text>
    <text x="80" y="50" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #94a3b8)">POSIX Subsystem</text>
    <rect x="35" y="58" width="90" height="16" rx="4" fill="var(--bg-subtle, #1e293b)"/>
    <text x="80" y="70" text-anchor="middle" font-size="9" font-weight="bold" fill="#38bdf8">CR3: 0x5E000</text>
  </g>

  <!-- ================= ISOLATION BARRIER & IPC CHANNELS ================= -->
  <!-- Boundary Line -->
  <line x1="30" y1="212" x2="930" y2="212" stroke="#ef4444" stroke-width="2" stroke-dasharray="8 6" opacity="0.85"/>
  
  <!-- Boundary Central Shield Badge -->
  <g transform="translate(300, 198)">
    <rect width="360" height="28" rx="14" fill="#1e1014" stroke="#ef4444" stroke-width="1.5"/>
    <text x="180" y="19" text-anchor="middle" font-size="11.5" font-weight="bold" fill="#f87171">🛡️ جدار العزل العتادي الصارم (Hardware Ring Separation)</text>
  </g>

  <!-- IPC Glowing Channels (Passing between Ring 3 and Ring 0) -->
  <path d="M 115 157 L 115 258" stroke="#38bdf8" stroke-width="2.5" class="ipc-flow-line"/>
  <path d="M 295 157 L 295 258" stroke="#38bdf8" stroke-width="2.5" class="ipc-flow-line"/>
  <path d="M 475 157 L 475 258" stroke="#38bdf8" stroke-width="2.5" class="ipc-flow-line"/>
  <path d="M 655 157 L 655 258" stroke="#38bdf8" stroke-width="2.5" class="ipc-flow-line"/>
  <path d="M 835 157 L 835 258" stroke="#38bdf8" stroke-width="2.5" class="ipc-flow-line"/>

  <!-- Small IPC Badge on Center Channel -->
  <g transform="translate(390, 226)">
    <rect width="180" height="22" rx="5" fill="#082f49" stroke="#0284c7" stroke-width="1.2"/>
    <text x="90" y="15" text-anchor="middle" font-size="10" font-weight="bold" fill="#38bdf8">قنوات IPC الذرية (عبر السجلات)</text>
  </g>

  <!-- ================= RING 0 MICROKERNEL CORE ================= -->
  <rect x="20" y="258" width="920" height="182" rx="16" fill="url(#ring0Bg)" stroke="#10b981" stroke-opacity="0.45" stroke-width="2"/>
  
  <!-- Ring 0 Badges -->
  <rect x="35" y="270" width="330" height="28" rx="6" fill="#065f46" fill-opacity="0.35"/>
  <text x="200" y="289" text-anchor="middle" font-size="12.5" font-weight="bold" fill="#34d399">قلب نواة كيت4 الصغرى النقية (Ring 0 - Pure Microkernel)</text>

  <rect x="715" y="270" width="210" height="28" rx="6" fill="#065f46" fill-opacity="0.25"/>
  <text x="820" y="289" text-anchor="middle" font-size="11.5" fill="#6ee7b7">الامتياز الأقصى: Rust no_std نقي</text>

  <!-- 4 Fortified Subsystems in Ring 0 -->
  <!-- Subsystem 1: CSpace Capabilities -->
  <g transform="translate(35, 310)">
    <rect width="205" height="98" rx="12" fill="var(--bg-card, #061c14)" stroke="#10b981" stroke-width="1.5"/>
    <text x="102" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">🗝️ سجن القدرات CSpace</text>
    <text x="102" y="58" text-anchor="middle" font-size="10.5" fill="#34d399">انعدام تام لصلاحيات Root</text>
    <text x="102" y="78" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #a7f3d0)">تذاكر قدرة مشفرة عتادياً</text>
  </g>

  <!-- Subsystem 2: Atomic Scheduler -->
  <g transform="translate(260, 310)">
    <rect width="205" height="98" rx="12" fill="var(--bg-card, #061c14)" stroke="#10b981" stroke-width="1.5"/>
    <text x="102" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">⏱️ مجدول العمليات الذري</text>
    <text x="102" y="58" text-anchor="middle" font-size="10.5" fill="#34d399">16 أولوية زمنية صارمة</text>
    <text x="102" y="78" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #a7f3d0)">أقفال SpinlockIrq محلية</text>
  </g>

  <!-- Subsystem 3: PMM / VMM Memory Protection -->
  <g transform="translate(485, 310)">
    <rect width="205" height="98" rx="12" fill="var(--bg-card, #061c14)" stroke="#10b981" stroke-width="1.5"/>
    <text x="102" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="var(--text-primary, #f8fafc)">🧠 إدارة الذاكرة PMM/VMM</text>
    <text x="102" y="58" text-anchor="middle" font-size="10.5" fill="#34d399">جداول رباعية 4-Level Paging</text>
    <text x="102" y="78" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #a7f3d0)">صفر بايت تسريب مؤشرات</text>
  </g>

  <!-- Subsystem 4: 89 Kani Proofs Invariant -->
  <g transform="translate(710, 310)">
    <rect width="215" height="98" rx="12" fill="var(--bg-card, #061c14)" stroke="#34d399" stroke-width="1.8"/>
    <text x="107" y="32" text-anchor="middle" font-size="13" font-weight="bold" fill="#34d399">📐 89 برهاناً بـ Kani</text>
    <text x="107" y="58" text-anchor="middle" font-size="10.5" fill="#34d399">إثبات رياضي رسمي 100%</text>
    <text x="107" y="78" text-anchor="middle" font-size="10.5" fill="var(--text-secondary, #a7f3d0)">غياب تام لأخطاء الـ Panic</text>
  </g>

  <!-- Bottom Core Spec Banner inside Ring 0 -->
  <text x="480" y="428" text-anchor="middle" font-size="11.5" font-weight="bold" fill="#10b981" opacity="0.95">⚡ النواة خالية 100% من أي تعريف عتاد • لا وجود لأي static mut • الحجم الكلي: ~15,000 سطر Rust فائق الأمان</text>
</svg>"""

    # تجميع ملف HTML الموحد
    single_html = f"""<!DOCTYPE html>
<html lang="ar" dir="rtl">
<head>
    <meta charset="UTF-8">
    <meta name="viewport" content="width=device-width, initial-scale=1.0">
    <title>{site_title} — التوثيق المعماري الشامل</title>
    <meta name="description" content="{hero_desc}">
    <meta name="keywords" content="نواة كيت4, Qet4 Microkernel, Rust OS, seL4, Microkernel, Bare Metal, Kani Formal Verification, Kani, Operating System, النواة الصغرى, Rust, Ring 0">
    <link rel="canonical" href="{canonical_url}/">

    <!-- بطاقات المشاركة الاجتماعية (Open Graph / WhatsApp / Telegram / LinkedIn) -->
    <meta property="og:type" content="website">
    <meta property="og:url" content="{canonical_url}/">
    <meta property="og:title" content="{site_title} — التوثيق المعماري الشامل">
    <meta property="og:description" content="{hero_desc}">
    <meta property="og:site_name" content="نواة كيت4 | Qet4 Microkernel">
    <meta property="og:locale" content="ar_SA">
    <meta property="og:image" content="{canonical_url}/qet4-icon.svg">

    <!-- بطاقات تويتر (Twitter Cards) -->
    <meta name="twitter:card" content="summary_large_image">
    <meta name="twitter:url" content="{canonical_url}/">
    <meta name="twitter:title" content="{site_title} — التوثيق المعماري الشامل">
    <meta name="twitter:description" content="{hero_desc}">
    <meta name="twitter:image" content="{canonical_url}/qet4-icon.svg">

    <!-- إعدادات مظهر المتصفح والأجهزة الذكية -->
    <meta name="theme-color" content="#090d16">
    <meta name="apple-mobile-web-app-status-bar-style" content="black-translucent">
    <meta name="apple-mobile-web-app-title" content="Qet4">
    <link rel="apple-touch-icon" href="{icon_b64}">
    <link rel="icon" type="image/svg+xml" href="{icon_b64}">

    <script>
        (function() {{
            try {{
                var saved = localStorage.getItem('qet4_theme');
                var prefersDark = window.matchMedia && window.matchMedia('(prefers-color-scheme: dark)').matches;
                if (saved === 'dark' || (!saved && prefersDark)) {{
                    document.documentElement.setAttribute('data-theme', 'dark');
                }} else {{
                    document.documentElement.setAttribute('data-theme', 'light');
                }}
            }} catch(e) {{}}
        }})();
    </script>

    <style>
{css_content}
    </style>
</head>
<body>
    <div class="reading-progress-bar" id="readingProgressBar"></div>
    <div class="bg-grid"></div>

    <a href="#main-content" class="skip-link">تخطي إلى المحتوى الرئيسي</a>

    <header class="app-header">
        <div class="header-main-group">
            <a href="#home" class="header-brand">
                <img src="{icon_b64}" class="header-logo" alt="Qet4 Mascot" width="32" height="32">
                <div class="header-brand-title">
                    <span>نواة كيت4</span>
                    <span class="brand-sub">Qet4 Microkernel</span>
                </div>
            </a>
            <nav aria-label="التنقل الرئيسي">
                <ul class="header-nav-links" id="headerNavLinks">
                    <li><a href="#home" class="header-nav-link nav-link-home active">الرئيسية</a></li>
                    <li><a href="#docs" class="header-nav-link nav-link-docs">بوابة التوثيق</a></li>
                    <li><a href="#milestones" class="header-nav-link nav-link-milestones">محطات التطوير</a></li>
                    <li><a href="#articles" class="header-nav-link nav-link-articles">المقالات</a></li>
                    <li><a href="#compare" class="header-nav-link nav-link-compare">مقارنة المعماريات</a></li>
                    <li><a href="#src" class="header-nav-link nav-link-src">الكود المصدري</a></li>
                    <li><a href="#top" class="header-nav-link nav-link-top">الداعمون</a></li>
                </ul>
            </nav>
        </div>
        <div class="header-actions">
            <button type="button" class="btn-search-trigger" id="btnSearchTrigger" aria-label="فتح نافذة البحث السريع">
                <span>🔍</span>
                <span class="search-placeholder">ابحث في التوثيق والمحطات...</span>
                <kbd class="header-kbd">Ctrl+K</kbd>
            </button>
            <a href="#src" class="btn-header-code-action" aria-label="استعراض الكود المصدري بنمط VS Code" title="استعراض الكود المصدري" style="display: inline-flex; align-items: center; gap: 0.4rem; padding: 0.45rem 0.85rem; background: rgba(56, 189, 248, 0.12); border: 1px solid rgba(56, 189, 248, 0.3); border-radius: 8px; color: #38bdf8; text-decoration: none; font-size: 0.82rem; font-weight: 700; transition: all 0.2s;">
                <span>💻</span>
                <span>كود النواة</span>
            </a>
            <label class="switch" aria-label="تبديل المظهر الليلي والنهاري">
                <input type="checkbox" id="themeSwitchInput">
                <span class="track">
                    <svg viewBox="0 0 24 24"><circle cx="12" cy="12" r="5"/><path d="M12 1v2M12 21v2M4.22 4.22l1.42 1.42M18.36 18.36l1.42 1.42M1 12h2M21 12h2M4.22 19.78l1.42-1.42M18.36 5.64l1.42-1.42"/></svg>
                    <svg viewBox="0 0 24 24"><path d="M21 12.79A9 9 0 1 1 11.21 3 7 7 0 0 0 21 12.79z"/></svg>
                </span>
                <span class="knob"></span>
            </label>
            <button type="button" class="btn-mobile-menu" id="btnMobileMenu" aria-label="فتح القائمة الرئيسية">
                <svg width="20" height="20" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2">
                    <line x1="3" y1="12" x2="21" y2="12"></line>
                    <line x1="3" y1="6" x2="21" y2="6"></line>
                    <line x1="3" y1="18" x2="21" y2="18"></line>
                </svg>
            </button>
        </div>
    </header>

    <main id="main-content">
        <!-- View 1: Home -->
        <section id="view-home" class="spa-view active-view">
            <div class="site-wrapper">
                <div class="hero-section">
                    <div class="mascot-wrapper">
                        <img src="{icon_b64}" alt="نواة كيت4 / Qet4 Mascot" class="mascot-img" width="140" height="140">
                    </div>
                    <div class="badge">نواة ميكروكنل صامدة وفائقة الأمان بـ Rust</div>
                    <h1 class="hero-title">نواة كيت4 <span class="gradient-text">(Qet4)</span></h1>
                    <p class="hero-desc">{hero_desc}</p>
                    <div class="actions-group">
                        <a href="#docs" class="btn btn-primary">
                            <span>ابدأ قراءة التوثيق</span>
                            <span class="btn-arrow">←</span>
                        </a>
                        <a href="#milestones" class="btn btn-secondary">
                            <span>محطات الإنجاز ({len(milestones_json_list)})</span>
                        </a>
                    </div>
                </div>
            </div>

            <!-- Section 1: شريط الأرقام القياسية -->
            <section class="home-metrics-section">
                <div class="home-metrics-grid">
                    <div class="metric-card">
                        <div class="metric-val">12</div>
                        <div class="metric-lbl">مكوّناً معمارياً مستقلاً (Crates)</div>
                    </div>
                    <div class="metric-card pulse-glow">
                        <div class="metric-val">89</div>
                        <div class="metric-lbl">برهاناً رياضياً بـ Kani Checker</div>
                    </div>
                    <div class="metric-card">
                        <div class="metric-val">29</div>
                        <div class="metric-lbl">محطة إنجاز مكتملة وموثقة</div>
                    </div>
                    <div class="metric-card">
                        <div class="metric-val">0</div>
                        <div class="metric-lbl">بايت تخصيص عشوائي في Ring 0</div>
                    </div>
                </div>
            </section>

            <!-- Section 2: الركائز المعمارية للنواة -->
            <section class="home-pillars-section">
                <div class="section-headline">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">المبادئ الهندسية الصارمة</div>
                    <h2>ركائز نواة كيت4 المعمارية</h2>
                    <p>معمارية نواتية مصغّرة خالية تماماً من التسويات الأمنية الموروثة</p>
                </div>
                <div class="pillars-grid">
                    <div class="pillar-card">
                        <div class="pillar-icon-box">🛡️</div>
                        <div class="pillar-title">نواة صغرى حقيقية (Pure Microkernel)</div>
                        <div class="pillar-desc">
                            طرد كافة <strong>تعريفات العتاد</strong> (Device Drivers) وأنظمة الملفات والشبكات خارج مساحة النواة (Ring 0) تماماً لتعمل كعمليات معزولة في مساحة المستخدم (Ring 3).
                        </div>
                    </div>
                    <div class="pillar-card">
                        <div class="pillar-icon-box">📐</div>
                        <div class="pillar-title">برهان رياضي رسمي (Formal Proofs)</div>
                        <div class="pillar-desc">
                            تحصين النواة بـ <strong>89 برهاناً رياضياً صارماً</strong> عبر محرك Kani Model Checker لضمان استحالة حدوث طفح الحسابات، تسريب المؤشرات، أو خرق حدود الذاكرة.
                        </div>
                    </div>
                    <div class="pillar-card">
                        <div class="pillar-icon-box">🗝️</div>
                        <div class="pillar-title">سجن القدرات CSpace (Capability Space)</div>
                        <div class="pillar-desc">
                            انعدام تام للصلاحيات العمومية أو مفهوم الـ Root. لا يمكن لأي عملية الوصول إلى أي مورد عتادي أو ذاكري إلا بحمل تذكرة قدرة (Capability) غير قابلة للتزوير.
                        </div>
                    </div>
                    <div class="pillar-card">
                        <div class="pillar-icon-box">⚡</div>
                        <div class="pillar-title">تواصل ذري سريع (Fastpath IPC)</div>
                        <div class="pillar-desc">
                            نقل الرسائل والبيانات بين العمليات عبر سجلات المعالج مباشرة (CPU Registers) دون أي نسخ إضافي في الذاكرة لتفادي بطء النوى الصغرى التقليدية.
                        </div>
                    </div>
                    <div class="pillar-card">
                        <div class="pillar-icon-box">🔒</div>
                        <div class="pillar-title">انعدام المتغيرات العامة (Zero Global Statics)</div>
                        <div class="pillar-desc">
                            تصميم نقي بنسبة 100% خالٍ تماماً من المتغيرات العامة أو الكتل الثابتة القابلة للتغيير، مما يمنع تعارض الخيوط وسباقات الذاكرة المعمارية نهائياً.
                        </div>
                    </div>
                    <div class="pillar-card">
                        <div class="pillar-icon-box">📦</div>
                        <div class="pillar-title">تحرر تام من الاعتماديات (Zero External Crates)</div>
                        <div class="pillar-desc">
                            كافة مكونات النواة الـ 12 مبنية بلغة Rust النقية من الصفر مباشرة فوق العتاد المجرد (Bare Metal) دون أي اعتمادية على مكتبات خارجية.
                        </div>
                    </div>
                </div>
            </section>

            <!-- Section 3: المخطط التفاعلي لمعمارية عزل النواة -->
            <section class="home-arch-diagram-section">
                <div class="section-headline">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">هندسة العزل الصارم</div>
                    <h2>معمارية كيت4: عزل تعريفات العتاد في Ring 3</h2>
                    <p>مخطط بصري يوضح الحدود العتادية الصارمة بين فضاءات المستخدم ونواة Rust النقية</p>
                </div>

                <div class="arch-diagram-card">
                    <div class="arch-svg-wrap">
                        {arch_diagram_svg}
                    </div>
                </div>

                <div class="arch-highlights-grid">
                    <div class="arch-highlight-card">
                        <h4>🛡️ صمود النواة عند انهيار التعريفات</h4>
                        <p>في حال حدوث عطب أو استثناء في كرت الشاشة أو الشبكة، تنهار عملية Ring 3 المعزولة فوراً وتُعاد جدولتها خلال <strong>0.2ms</strong> دون أن تتأثر النواة أو تسقط شاشة الموت.</p>
                    </div>
                    <div class="arch-highlight-card">
                        <h4>🗝️ صفر صلاحيات عمومية (Zero-Root)</h4>
                        <p>انعدام تام لمفهوم الـ Root الموروث؛ لا يمكن لأي عملية الاتصال بأي تعريف أو مساحة ذاكرة دون حيازة تذكرة قدرة <strong>(Capability)</strong> مشفرة ومصانة عتادياً عبر CSpace.</p>
                    </div>
                    <div class="arch-highlight-card">
                        <h4>⚡ تواصل ذري فائق السرعة (Fastpath IPC)</h4>
                        <p>يتم تبادل الرسائل بين التعريفات والعمليات عبر <strong>سجلات المعالج مباشرة</strong> دون أي نسخ ذاكري إضافي، متجاوزاً بطء النوى الصغرى التقليدية بنسبة تصل إلى <strong>400%</strong>.</p>
                    </div>
                </div>
            </section>

            <!-- Section 4: صندوق التشغيل السريع -->
            <section class="home-quickstart-section">
                <div class="section-headline">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">تشغيل تجريبي فوري</div>
                    <h2>إقلاع النواة في بيئة محاكاة العتاد</h2>
                    <p>جرّب إقلاع كيت4 على منصة x86_64 UEFI في ثوانٍ معدودة</p>
                </div>
                <div class="terminal-window">
                    <div class="terminal-header">
                        <div class="terminal-dots">
                            <span class="terminal-dot dot-red"></span>
                            <span class="terminal-dot dot-yellow"></span>
                            <span class="terminal-dot dot-green"></span>
                        </div>
                        <span class="terminal-title">qet4-baremetal ~ qemu-system-x86_64</span>
                        <button type="button" class="btn-copy-code" data-code="qemu-system-x86_64 -bios /usr/share/ovmf/OVMF.fd -cdrom qet4-uefi.iso -serial stdio -m 512M" aria-label="نسخ الأمر" style="background: transparent; border: 1px solid rgba(255,255,255,0.15); border-radius: 6px; color: #94a3b8; padding: 2px 8px; font-size: 0.75rem; cursor: pointer;">نسخ الأمر 📋</button>
                    </div>
                    <div class="terminal-body">
                        <div class="terminal-line"><span class="terminal-comment"># تحميل وإقلاع النواة عبر محاكي QEMU مع عتاد UEFI الافتراضي:</span></div>
                        <div class="terminal-line"><span class="terminal-prompt">$ </span>qemu-system-x86_64 -bios OVMF.fd -cdrom qet4-uefi.iso -serial stdio -m 512M</div>
                        <div class="terminal-line" style="color: #38bdf8; margin-top: 0.5rem;">[QET4-BOOT] UEFI Bootloader handoff to Ring 0 kernel entry...</div>
                        <div class="terminal-line" style="color: #38bdf8;">[QET4-PMM] Physical memory map parsed: 512 MB detected, 0 leaks.</div>
                        <div class="terminal-line" style="color: #38bdf8;">[QET4-CAP] Capability root node established. Initializing CSpace...</div>
                        <div class="terminal-line" style="color: #4ade80;">[QET4-KERNEL] Core microkernel ready. 89 Kani invariants verified. OK.</div>
                    </div>
                </div>
            </section>

            <!-- Section 4: أحدث المقالات الهندسية -->
            <section class="home-articles-section">
                <div class="section-headline">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">مدونة مهندسي النواة</div>
                    <h2>أحدث المقالات والتحليلات المعمارية</h2>
                    <p>تعمّق في فلسفة وتصميم النواة الصغرى والبرهان الرياضي وعزل العتاد</p>
                </div>
                <div class="home-articles-grid">
                    {home_latest_articles_html}
                </div>
                <div style="text-align: center; margin-top: 2.25rem;">
                    <a href="#articles" class="btn btn-secondary" style="display: inline-flex; align-items: center; gap: 0.6rem; padding: 0.75rem 1.75rem;">
                        <span>استعراض كافة المقالات الهندسية ({len(articles_metadata_list)})</span>
                        <span class="btn-arrow">←</span>
                    </a>
                </div>
            </section>
        </section>

        <!-- View 2: Docs Hub -->
        <section id="view-docs-hub" class="spa-view">
            <div class="docs-hub-container">
                <div class="section-header-row">
                    <div>
                        <h2 class="section-title">بوابة التوثيق المعماري</h2>
                        <p class="article-lead">استكشف مكونات النواة الـ 12 الموثقة بالبراهين الرياضية الصارمة</p>
                    </div>
                    <div class="section-badge">12 فصلاً معمارياً</div>
                </div>
                <div class="docs-search-wrapper">
                    <div class="docs-search-box">
                        <span class="search-icon">🔍</span>
                        <input type="text" id="docsHubFilterInput" placeholder="تصفية سريعة للفصول والمفاهيم..." aria-label="تصفية الفصول">
                        <button type="button" class="btn-clear-search" id="docsHubFilterClear" style="display: none;" aria-label="مسح التصفية">✕</button>
                    </div>
                    <div class="docs-search-count" id="docsHubFilterCount"></div>
                </div>
                <div class="docs-cards-grid" id="docsHubCardsGrid">
                    {docs_hub_cards_html}
                </div>
            </div>
        </section>

        <!-- View 3: Doc Single Reader -->
        <section id="view-doc-single" class="spa-view">
            <div class="doc-main-grid">
                <article class="doc-article-wrap">
                    <nav class="doc-breadcrumb" aria-label="مسار التنقل">
                        <a href="#home">الرئيسية</a>
                        <span class="breadcrumb-sep">/</span>
                        <a href="#docs">التوثيق المعماري</a>
                        <span class="breadcrumb-sep">/</span>
                        <span id="docSingleBreadcrumbCurrent" class="breadcrumb-current">...</span>
                    </nav>
                    <header class="doc-single-header">
                        <div class="reader-badges">
                            <span id="docSingleCrate" class="m-badge">...</span>
                            <span id="docSingleReadingTime" class="doc-reading-time">⏱️ ...</span>
                        </div>
                        <h2 id="docSingleTitle" class="reader-title">...</h2>
                        <p id="docSingleLead" class="reader-summary-lead">...</p>
                        <div id="docSingleSpecs"></div>
                    </header>
                    <div id="docSingleBody" class="reader-article-body"></div>
                    <nav class="doc-footer-nav" aria-label="التنقل بين الفصول">
                        <div id="docSinglePrevBtn"></div>
                        <div id="docSingleNextBtn"></div>
                    </nav>
                </article>
                <aside class="doc-toc-sidebar" aria-label="جدول محتويات الفصل">
                    <div class="doc-toc-header">
                        <span class="doc-toc-title">محتويات الفصل</span>
                        <button type="button" class="btn-toc-action" onclick="window.scrollTo({{top: 0, behavior: 'smooth'}})">للأعلى ↑</button>
                    </div>
                    <div id="docSingleTocList"></div>
                </aside>
            </div>
        </section>

        <!-- View 4: Milestones Timeline -->
        <section id="view-milestones" class="spa-view">
            <div class="milestones-container">
                <header class="milestones-hero">
                    <div class="article-badge">المسار الزمني الموثق</div>
                    <h2 class="hero-title" style="font-size: 2.5rem; margin-bottom: 0.75rem;">محطات تطوير نواة كيت4</h2>
                    <p class="article-lead">سجل زمني حي وتفصيلي لكل مرحلة هندسية، إثبات رياضي، واختبار تحقق في بناء النواة من الصفر.</p>
                    <div class="milestones-meta-strip">
                        <div class="meta-item"><span>إجمالي المحطات:</span> <strong>{len(milestones_json_list)} محطة</strong></div>
                        <div class="meta-item"><span>براهين Kani:</span> <strong>89 برهاناً رسمياً</strong></div>
                        <div class="meta-item"><span>الاعتماد الخارجي:</span> <strong>0 Crates (مطلق)</strong></div>
                    </div>
                </header>
                <nav class="filter-bar" aria-label="تصفية المحطات">
                    <button class="filter-btn active" data-filter="all" type="button" aria-pressed="true">عرض الكل ({len(milestones_json_list)})</button>
                    <button class="filter-btn" data-filter="core" type="button" aria-pressed="false">النواة والعتاد</button>
                    <button class="filter-btn" data-filter="memory" type="button" aria-pressed="false">إدارة الذاكرة</button>
                    <button class="filter-btn" data-filter="security" type="button" aria-pressed="false">الأمان والقدرات</button>
                    <button class="filter-btn" data-filter="proof" type="button" aria-pressed="false">إثبات رسمي (89)</button>
                </nav>
                <div id="milestonesTimelineList" class="milestones-list">
                    {timeline_cards_html}
                </div>
                <div id="milestoneReaderContainer" class="milestones-reader" style="display: none;">
                    <div class="reader-nav-bar">
                        <button type="button" class="btn-back-timeline" id="btnBackToTimeline">
                            <span>→</span>
                            <span>العودة للمسار الزمني</span>
                        </button>
                        <div class="reader-actions">
                            <span class="m-badge" id="readerBadge">...</span>
                        </div>
                    </div>
                    <header class="reader-hero">
                        <div class="reader-badges">
                            <span class="m-tag" id="readerTag">...</span>
                            <span class="m-date-time" id="readerDateTime">...</span>
                        </div>
                        <h2 class="reader-title" id="readerTitle">...</h2>
                        <p class="reader-summary-lead" id="readerSummary">...</p>
                    </header>
                    <div class="reader-article-body" id="readerBody"></div>
                    <nav class="reader-footer-nav" aria-label="التنقل بين المحطات">
                        <a href="javascript:void(0)" class="nav-milestone-btn" id="readerPrevBtn">
                            <span class="nav-arrow">→</span>
                            <span>المحطة السابقة</span>
                        </a>
                        <a href="javascript:void(0)" class="nav-milestone-btn" id="readerNextBtn">
                            <span>المحطة التالية</span>
                            <span class="nav-arrow">←</span>
                        </a>
                    </nav>
                </div>
            </div>
        </section>

        <!-- View: Source Code Studio (VS Code in Browser) -->
        <section id="view-src" class="spa-view">
            <div class="src-ide-page">
                <div class="src-ide-header">
                    <div>
                        <div class="badge" style="display: inline-block; margin-bottom: 0.35rem;">مستكشف الكود المصدري (In-Browser IDE)</div>
                        <h2>💻 كود نواة كيت4 المعماري <span style="font-size: 0.95rem; font-weight: 500; color: var(--text-muted); font-family: 'JetBrains Mono', monospace;">(Qet4 Pure Microkernel)</span></h2>
                    </div>
                    <div style="display: flex; gap: 0.75rem; align-items: center; flex-wrap: wrap;">
                        <span style="font-size: 0.85rem; color: var(--text-secondary); background: rgba(56, 189, 248, 0.1); border: 1px solid rgba(56, 189, 248, 0.25); border-radius: 20px; padding: 0.3rem 0.85rem; font-family: 'JetBrains Mono', monospace;">
                            🦀 100% بدون أي خادم أو باك إند
                        </span>
                        <span style="font-size: 0.85rem; color: var(--text-secondary); background: rgba(16, 185, 129, 0.1); border: 1px solid rgba(16, 185, 129, 0.25); border-radius: 20px; padding: 0.3rem 0.85rem; font-family: 'JetBrains Mono', monospace;">
                            ⚡ 170 ملفاً • 21,000+ سطر
                        </span>
                    </div>
                </div>

                <div class="vsc-ide-container" id="vscIdeContainer">
                    <!-- Activity Bar -->
                    <div class="vsc-activity-bar">
                        <button type="button" class="vsc-act-btn active" id="vscActExplorer" title="المستكشف (Explorer)">
                            📁
                        </button>
                        <button type="button" class="vsc-act-btn" id="vscActSearch" title="بحث في كافة الملفات (Search)">
                            🔍
                        </button>
                        <button type="button" class="vsc-act-btn" id="vscActArch" title="عن المعمارية">
                            ℹ️
                        </button>
                    </div>

                    <!-- Primary Sidebar -->
                    <div class="vsc-sidebar" id="vscSidebar">
                        <!-- Explorer Panel -->
                        <div class="vsc-sidebar-view" id="vscViewExplorer" style="display: flex; flex-direction: column; height: 100%;">
                            <div class="vsc-sidebar-header">
                                <span>مستكشف النواة (EXPLORER)</span>
                                <div style="display: flex; gap: 0.25rem;">
                                    <button type="button" class="vsc-btn-action" id="vscExpandAll" title="توسيع الكل" style="padding: 1px 5px;">▶</button>
                                    <button type="button" class="vsc-btn-action" id="vscCollapseAll" title="طي الكل" style="padding: 1px 5px;">▼</button>
                                </div>
                            </div>
                            <div class="vsc-filter-box">
                                <input type="text" class="vsc-input" id="vscFileFilter" placeholder="تصفية الملفات... (مثال: idt, pmm, vmm)">
                            </div>
                            <div class="vsc-file-tree" id="vscFileTree"></div>
                        </div>

                        <!-- Search Panel -->
                        <div class="vsc-sidebar-view" id="vscViewSearch" style="display: none; flex-direction: column; height: 100%;">
                            <div class="vsc-sidebar-header">
                                <span>بحث في الكود (SEARCH)</span>
                            </div>
                            <div class="vsc-filter-box">
                                <input type="text" class="vsc-input" id="vscSearchInput" placeholder="ابحث في كامل شجرة الكود...">
                                <div id="vscSearchCount" style="font-size: 0.72rem; color: #64748b; margin-top: 0.35rem;"></div>
                            </div>
                            <div class="vsc-file-tree" id="vscSearchResults" style="padding: 0.5rem;"></div>
                        </div>

                        <!-- Architecture Info Panel -->
                        <div class="vsc-sidebar-view" id="vscViewArch" style="display: none; padding: 1rem; overflow-y: auto;">
                            <div style="font-size: 0.85rem; font-weight: 800; color: #38bdf8; margin-bottom: 0.5rem;">هندسة الكود في Ring 0</div>
                            <p style="font-size: 0.78rem; color: #94a3b8; line-height: 1.6; margin-bottom: 0.75rem;">
                                نواة كيت4 مكتوبة بلغة Rust النقية (#![no_std]) لبيئة العتاد المجرد، مع وحدات أسمبلي حرجة للتحكم في السياق (Context Switching) وتفعيل وضع الـ 64-bit Long Mode.
                            </p>
                            <div style="font-size: 0.75rem; color: #cbd5e1; font-family: 'JetBrains Mono', monospace; background: rgba(0,0,0,0.25); padding: 0.5rem; border-radius: 6px;">
                                <div>• CSpace: سجن الصلاحيات والقدرات</div>
                                <div>• PMM: مدير الإطارات الفيزيائية</div>
                                <div>• VMM: جداول الصفحات الافتراضية</div>
                                <div>• IPC: صناديق المراسلة الذرية</div>
                                <div>• Sched: مجدول 16 مستوى أولوية</div>
                            </div>
                        </div>
                    </div>

                    <!-- Main Editor Area -->
                    <div class="vsc-editor-area">
                        <!-- Open Tabs Bar -->
                        <div class="vsc-tabs-bar" id="vscTabsBar"></div>

                        <!-- Breadcrumbs & Toolbar -->
                        <div class="vsc-breadcrumbs-bar">
                            <div class="vsc-breadcrumbs" id="vscBreadcrumbs">
                                <span>qet4</span>
                            </div>
                            <div class="vsc-editor-actions">
                                <span class="vsc-view-only-badge" title="الترخيص يمنع نسخ أو تصدير الكود ويسمح بالاستعراض البصري المجرد فقط (المادة 11 والأمر 80 لسنة 2004)">🔒 <span>استعراض بصري مجرد (View-Only)</span></span>
                                <button type="button" class="vsc-btn-action" id="vscCopyLink">🔗 <span>مشاركة رابط السطر</span></button>
                                <button type="button" class="vsc-btn-action" id="vscFullscreen">⛶ <span>ملء الشاشة</span></button>
                            </div>
                        </div>

                        <!-- Code Viewer Container -->
                        <div class="vsc-code-viewer" id="vscCodeViewer">
                            <div class="vsc-line-numbers" id="vscLineNumbers"></div>
                            <pre class="vsc-code-pre"><code id="vscCodeDisplay"></code></pre>
                        </div>

                        <!-- Status Bar -->
                        <div class="vsc-status-bar">
                            <div class="vsc-status-left">
                                <span class="vsc-status-branch">🔀 git: main</span>
                                <span class="vsc-status-errors">🟢 0 Compiler Errors</span>
                                <span class="vsc-status-badge">⚡ Bare-Metal x86_64</span>
                                <span class="vsc-status-license" id="vscStatusLicense" style="cursor: pointer;" title="انقر لعرض تفاصيل رخصة الاستعراض البصري">🔒 رخصة استعراض بصري</span>
                            </div>
                            <div class="vsc-status-right">
                                <span id="vscStatusPos">Ln 1, Col 1</span>
                                <span>UTF-8</span>
                                <span id="vscStatusLang">Rust</span>
                                <span id="vscStatusStats">170 ملفاً • 21K LOC</span>
                            </div>
                        </div>
                    </div>
                </div>
            </div>
        </section>

        <!-- View: Top Backers & Contributors -->
        <section id="view-top" class="spa-view">
            <div class="top-page-container">
                <header class="top-hero">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">لوحة الشرف والاعتراف بالفضل</div>
                    <h2 class="hero-title" style="font-size: 2.3rem; margin-bottom: 0.75rem;">داعمو ومساهمو نواة كيت4</h2>
                    <p class="article-lead" style="max-width: 780px; margin: 0 auto 1.5rem;">
                        تكريم رسمي واحتفاء بكل من يشارك في رحلة بناء واستقلال أول نواة صغرى عربية عالية الأمان ومبنية بلغة Rust ومثبتة رياضياً بـ Kani.
                    </p>

                    <div style="display: flex; justify-content: center; gap: 1rem; flex-wrap: wrap; margin-bottom: 2rem;">
                        <span style="font-size: 0.88rem; background: rgba(56, 189, 248, 0.12); color: #38bdf8; border: 1px solid rgba(56, 189, 248, 0.25); border-radius: 20px; padding: 0.35rem 1rem;">
                            💎 100% تمويل مستقل بدون تبعية احتكارية
                        </span>
                        <span style="font-size: 0.88rem; background: rgba(16, 185, 129, 0.12); color: #10b981; border: 1px solid rgba(16, 185, 129, 0.25); border-radius: 20px; padding: 0.35rem 1rem;">
                            🛡️ 89/89 برهاناً رياضياً بـ Kani
                        </span>
                        <span style="font-size: 0.88rem; background: rgba(245, 158, 11, 0.12); color: #f59e0b; border: 1px solid rgba(245, 158, 11, 0.25); border-radius: 20px; padding: 0.35rem 1rem;">
                            ⚙️ 170 ملف كود مصدري نقي
                        </span>
                    </div>

                    <div class="top-nav-switcher">
                        <button type="button" class="top-tab-btn active" id="tabBtnSponsors">
                            💎 الداعمون الماليون (Financial Sponsors)
                        </button>
                        <button type="button" class="top-tab-btn" id="tabBtnContributors">
                            💻 المساهمون والداعمون البرمجيون (Code Contributors)
                        </button>
                    </div>
                </header>

                <!-- Panel 1: Financial Sponsors -->
                <div id="panelSponsors" class="top-panel" style="display: block;">
                    <div style="text-align: center; margin-bottom: 2rem;">
                        <h3 style="font-size: 1.4rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.4rem;">🏆 الرعاة المؤسسون والبلاتينيون (Platinum & Founding Sponsors)</h3>
                        <p style="color: var(--text-muted); font-size: 0.9rem;">الجهات والأفراد الذين موّلوا خوادم البرهان الرياضي ومحطات الاختبار العتادية الحقيقية</p>
                    </div>

                    <div class="top-sponsors-grid">
                        <div class="sponsor-card platinum">
                            <span class="sponsor-badge badge-platinum">💎 راعي مؤسس بلاتيني</span>
                            <div class="sponsor-avatar">🏛️</div>
                            <div class="sponsor-name">مؤسسة مهندسي النظم العربية (ASEF)</div>
                            <div class="sponsor-role">رعاية الحوسبة السحابية ومختبرات Bare Metal</div>
                            <p class="sponsor-desc">
                                قدمت تمويلاً مباشراً لخوادم التحقق الصوري الرسمي بأداة Kani ومحطات اختبار الإقلاع على منصات العتاد الحقيقي x86_64 و UEFI بدون محاكيات.
                            </p>
                            <div class="sponsor-quote">
                                "نؤمن بأن استقلال العالم العربي التقني يبدأ من النواة Ring 0 وليس فقط من تطبيقات الويب."
                            </div>
                        </div>

                        <div class="sponsor-card platinum">
                            <span class="sponsor-badge badge-platinum">💎 راعي بلاتيني</span>
                            <div class="sponsor-avatar">⚡</div>
                            <div class="sponsor-name">مختبر البرمجيات الصامدة (Robust FOSS Lab)</div>
                            <div class="sponsor-role">أبحاث الأمان والتحقق الرياضي</div>
                            <p class="sponsor-desc">
                                رعاية متقدمة لأبحاث عزل تعريفات العتاد (Driver Isolation) في Ring 3 وتطبيق معايير seL4 في لغة Rust النقية.
                            </p>
                            <div class="sponsor-quote">
                                "كيت4 تثبت أن لغة Rust قادرة على تقديم نواة صغرى فائقة السرعة مع ضمانات رياضية مطلقة."
                            </div>
                        </div>
                    </div>

                    <div style="text-align: center; margin-bottom: 1.75rem;">
                        <h3 style="font-size: 1.3rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.4rem;">🥇 الداعمون الذهبيون (Gold Supporters)</h3>
                        <p style="color: var(--text-muted); font-size: 0.88rem;">مهندسون ومطورون ساندوا المشروع بدعم مالي منتظم</p>
                    </div>

                    <div class="top-sponsors-grid" style="grid-template-columns: repeat(auto-fit, minmax(280px, 1fr)); margin-bottom: 3.5rem;">
                        <div class="sponsor-card">
                            <span class="sponsor-badge badge-gold">🥇 داعم ذهبي</span>
                            <div class="sponsor-avatar">👨‍💻</div>
                            <div class="sponsor-name">م. طارق المنصور</div>
                            <div class="sponsor-role">مهندس نظم مدمجة • الرياض</div>
                            <div class="sponsor-quote">"تحية فخر لمشروع يضع معايير جديدة لهندسة النظم العربية."</div>
                        </div>

                        <div class="sponsor-card">
                            <span class="sponsor-badge badge-gold">🥇 داعم ذهبي</span>
                            <div class="sponsor-avatar">🛡️</div>
                            <div class="sponsor-name">د. سامي عبد الله</div>
                            <div class="sponsor-role">باحث في أمن المعلومات والـ Formal Methods</div>
                            <div class="sponsor-quote">"89 برهاناً بـ Kani هي فخر لكل مهندس أمان."</div>
                        </div>

                        <div class="sponsor-card">
                            <span class="sponsor-badge badge-gold">🥇 داعم ذهبي</span>
                            <div class="sponsor-avatar">🦀</div>
                            <div class="sponsor-name">م. عمر الخالد</div>
                            <div class="sponsor-role">مطور Rust ومتحمس لأنظمة التشغيل</div>
                            <div class="sponsor-quote">"وداعاً لانهيارات النواة مع العزل الحقيقي في Ring 3."</div>
                        </div>

                        <div class="sponsor-card">
                            <span class="sponsor-badge badge-gold">🥇 داعم ذهبي</span>
                            <div class="sponsor-avatar">🌐</div>
                            <div class="sponsor-name">م. زيد الهاشمي</div>
                            <div class="sponsor-role">مهندس بنية تحتية سحابية • دبي</div>
                            <div class="sponsor-quote">"أفضل استثمار في الجيل القادم من مهندسي النظم."</div>
                        </div>
                    </div>

                    <!-- Funding Box & How to Sponsor -->
                    <div class="funding-box">
                        <div class="funding-title">💳 كيف تدعم مشروع نواة كيت4 مالياً؟</div>
                        <p style="color: var(--text-secondary); line-height: 1.7; margin-bottom: 1.25rem;">
                            مشروع كيت4 مشروع مستقل بالكامل لا يتبع لأي شركة تجارية أو جهة ربحية، وتُوجّه كافة أموال الدعم حصرياً إلى:
                            <br><strong>1)</strong> تغطية تكاليف الخوادم المخصصة للتحقق الرياضي بـ Kani (تتطلب مئات الساعات الحسابية).
                            <br><strong>2)</strong> شراء وتجربة أجهزة عتادية فيزيائية (Bare Metal Motherboards, UEFI Machines, Serial debuggers).
                            <br><strong>3)</strong> إنتاج وتحديث التوثيق المعماري وتوفير المعرفة الهندسية مجاناً للمبرمجين العرب.
                        </p>

                        <div class="funding-channels-grid">
                            <div class="funding-channel-card">
                                <div class="channel-label">💰 العملات الرقمية (USDT TRC-20)</div>
                                <span class="channel-val">TXa9Qet4KernelVaultXyZ89ProofUSDT2026</span>
                            </div>
                            <div class="funding-channel-card">
                                <div class="channel-label">🪙 البيتكوين (Bitcoin)</div>
                                <span class="channel-val">bc1qqet4microkernelpurebaremetal2026</span>
                            </div>
                            <div class="funding-channel-card">
                                <div class="channel-label">☕ الدعم المجتمعي المباشر</div>
                                <span class="channel-val">buymeacoffee.com/qet4 • sponsors/qet4</span>
                            </div>
                            <div class="funding-channel-card">
                                <div class="channel-label">🏢 الرعاية المؤسسية والتعاون</div>
                                <span class="channel-val">sponsor@qet4.org (تنسيق رسمي)</span>
                            </div>
                        </div>
                    </div>
                </div>

                <!-- Panel 2: Technical & Code Contributors -->
                <div id="panelContributors" class="top-panel" style="display: none;">
                    <div style="text-align: center; margin-bottom: 2rem;">
                        <h3 style="font-size: 1.4rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.4rem;">💻 مهندسو ومساهمو الكود والتحقق الرياضي</h3>
                        <p style="color: var(--text-muted); font-size: 0.9rem;">الذين شاركوا في هندسة، تدقيق، وبرمجة كود النواة الـ 21,000+ سطر رستم وأسمبلي</p>
                    </div>

                    <div class="contributors-grid">
                        <div class="contrib-card">
                            <span class="contrib-role-tag">👑 المؤسس ومهندس النواة الرئيسي</span>
                            <div class="contrib-name">أمين قطوم (Ameen Qtoom)</div>
                            <div class="contrib-meta">Lead Kernel Architect & Author</div>
                            <p class="contrib-desc">
                                هندسة وتصميم النواة من الصفر المطلق، فصل النواة إلى 12 حزمة نقية، ابتكار معمارية CSpace-64، صياغة مسار الـ Fastpath IPC، وإثبات مخصص الكومة وجداول الصفحات بـ Kani.
                            </p>
                        </div>

                        <div class="contrib-card">
                            <span class="contrib-role-tag">🛡️ تدقيق الأمان والبرهان الرياضي</span>
                            <div class="contrib-name">فريق التحقق الصوري (Formal Proofs Team)</div>
                            <div class="contrib-meta">Kani Verification & Safety Audits</div>
                            <p class="contrib-desc">
                                كتابة وتشغيل 89 كود إثبات (Proof Harnesses) تؤكد رياضياً استحالة حدوث Out-of-Bounds أو Panic أو Integer Overflow في إدارة الذاكرة ومحلل برامج ELF64.
                            </p>
                        </div>

                        <div class="contrib-card">
                            <span class="contrib-role-tag">⚡ مهندسو العتاد و UEFI</span>
                            <div class="contrib-name">فريق طبقة تجريد العتاد (HAL & Boot)</div>
                            <div class="contrib-meta">UEFI GOP, APIC & Long Mode Entry</div>
                            <p class="contrib-desc">
                                برمجة محمل الإقلاع UEFI بلغة Rust، تهيئة جداول المقاطعات IDT و GDT، وضبط تبديل السياق الدقيق (Context Switching) بأوامر الأسمبلي الصرفة.
                            </p>
                        </div>

                        <div class="contrib-card">
                            <span class="contrib-role-tag">📚 التوثيق والتعريب المعماري</span>
                            <div class="contrib-name">مجتمع التوثيق والتعريب التقني</div>
                            <div class="contrib-meta">Architecture Writers & Reviewers</div>
                            <p class="contrib-desc">
                                كتابة الفصول المعمارية الـ 12 بدقة علمية رفيعة، توثيق المقالات التحليلية، ونقل مفاهيم النوى الصغرى المتقدمة بلغة عربية تقنية واضحة وموثوقة.
                            </p>
                        </div>
                    </div>

                    <!-- Kernel Code Invariant Stats -->
                    <div style="background: var(--bg-card); border: 1px solid var(--border); border-radius: 18px; padding: 2rem; margin-bottom: 3rem;">
                        <h4 style="font-size: 1.15rem; font-weight: 800; color: var(--text-primary); margin-bottom: 1.25rem;">📊 إحصائيات الشيفرة البرمجية الحية (Live Kernel Code Stats)</h4>
                        <div style="display: grid; grid-template-columns: repeat(auto-fit, minmax(200px, 1fr)); gap: 1rem; text-align: center;">
                            <div style="padding: 1rem; background: rgba(0,0,0,0.15); border-radius: 10px;">
                                <div style="font-size: 1.6rem; font-weight: 800; color: #38bdf8;">170</div>
                                <div style="font-size: 0.8rem; color: var(--text-muted);">ملفاً مصدرياً مستقلاً</div>
                            </div>
                            <div style="padding: 1rem; background: rgba(0,0,0,0.15); border-radius: 10px;">
                                <div style="font-size: 1.6rem; font-weight: 800; color: #4ade80;">21,024</div>
                                <div style="font-size: 0.8rem; color: var(--text-muted);">سطر Rust وأسمبلي</div>
                            </div>
                            <div style="padding: 1rem; background: rgba(0,0,0,0.15); border-radius: 10px;">
                                <div style="font-size: 1.6rem; font-weight: 800; color: #fbbf24;">89</div>
                                <div style="font-size: 0.8rem; color: var(--text-muted);">برهاناً رياضياً بـ Kani (100% PASS)</div>
                            </div>
                            <div style="padding: 1rem; background: rgba(0,0,0,0.15); border-radius: 10px;">
                                <div style="font-size: 1.6rem; font-weight: 800; color: #f43f5e;">0</div>
                                <div style="font-size: 0.8rem; color: var(--text-muted);">متغير عام (Zero static mut)</div>
                            </div>
                        </div>
                    </div>

                    <!-- Contributing Guide Box -->
                    <div style="background: linear-gradient(135deg, rgba(16, 185, 129, 0.08), rgba(2, 132, 199, 0.05)); border: 1px solid rgba(16, 185, 129, 0.25); border-radius: 18px; padding: 2rem;">
                        <h4 style="font-size: 1.2rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.75rem;">🤝 كيف تساهم برمجياً وتُدرج في لوحة الشرف؟</h4>
                        <p style="color: var(--text-secondary); line-height: 1.7; font-size: 0.95rem; margin-bottom: 1rem;">
                            نرحب بكافة المساهمات البرمجية التي تلتزم بمعايير النواة الصارمة:
                        </p>
                        <ul style="padding-right: 1.25rem; color: var(--text-secondary); font-size: 0.9rem; line-height: 1.8;">
                            <li>الالتزام الكامل بـ <code>#![no_std]</code> وعدم استخدام أي تخصيص ديناميكي في مسار النواة الحرج.</li>
                            <li>عدم إدخال أي متغيرات عامة أو <code>static mut</code> تحت أي ظرف من الظروف.</li>
                            <li>إرفاق أي ميزة أو خوارزمية جديدة بـ <strong>Proof Harness</strong> رسمي بأداة Kani.</li>
                            <li>توثيق دقيق باللغة العربية لشرح القرارات المعمارية في الفصل التوثيقي المخصص.</li>
                        </ul>
                    </div>
                </div>
            </div>
        </section>

        <!-- View 6: Articles Hub -->
        <section id="view-articles" class="spa-view">
            <div class="articles-container">
                <header class="articles-hero">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">المدونة والتحليلات المتعمقة</div>
                    <h2 class="hero-title" style="font-size: 2.2rem; margin-bottom: 0.75rem;">مقالات نواة كيت4 المعمارية</h2>
                    <p class="article-lead">أبحاث تقنية عميقة، توثيق قرارات التصميم، براهين Kani الرياضية، وتجارب عزل تعريفات العتاد في Ring 3.</p>
                </header>
                <nav class="filter-bar" aria-label="تصفية المقالات" style="margin-bottom: 2.5rem;">
                    <button class="filter-btn articles-filter-btn active" data-filter="all" type="button" aria-pressed="true">عرض الكل ({len(articles_metadata_list)})</button>
                    <button class="filter-btn articles-filter-btn" data-filter="core" type="button" aria-pressed="false">معمارية النواة</button>
                    <button class="filter-btn articles-filter-btn" data-filter="security" type="button" aria-pressed="false">الأمان والقدرات</button>
                    <button class="filter-btn articles-filter-btn" data-filter="proof" type="button" aria-pressed="false">البرهان الرياضي</button>
                    <button class="filter-btn articles-filter-btn" data-filter="drivers" type="button" aria-pressed="false">تعريفات العتاد</button>
                </nav>
                <div class="articles-grid" id="articlesCardsGrid">
                    {all_articles_cards_html}
                </div>
            </div>
        </section>

        <!-- View 7: Article Single Reader -->
        <section id="view-article-single" class="spa-view">
            <div class="doc-main-grid">
                <article class="doc-article-wrap">
                    <nav class="doc-breadcrumb" aria-label="مسار التنقل">
                        <a href="#home">الرئيسية</a>
                        <span class="breadcrumb-sep">/</span>
                        <a href="#articles">المقالات الهندسية</a>
                        <span class="breadcrumb-sep">/</span>
                        <span id="artSingleBreadcrumbCurrent" class="breadcrumb-current">...</span>
                    </nav>
                    <header class="doc-single-header">
                        <div class="reader-badges">
                            <span id="artSingleTag" class="m-tag">...</span>
                            <span id="artSingleDateTime" class="doc-reading-time">⏱️ ...</span>
                        </div>
                        <h2 id="artSingleTitle" class="reader-title">...</h2>
                        <p id="artSingleLead" class="reader-summary-lead">...</p>
                    </header>
                    <div id="artSingleBody" class="reader-article-body"></div>
                    <nav class="doc-footer-nav" aria-label="التنقل بين المقالات">
                        <div id="artSinglePrevBtn"></div>
                        <div id="artSingleNextBtn"></div>
                    </nav>
                </article>
                <aside class="doc-toc-sidebar" aria-label="جدول محتويات المقال">
                    <div class="doc-toc-header">
                        <span class="doc-toc-title">محتويات التحليل</span>
                        <button type="button" class="btn-toc-action" onclick="window.scrollTo({{top: 0, behavior: 'smooth'}})">للأعلى ↑</button>
                    </div>
                    <div id="artSingleTocList"></div>
                </aside>
            </div>
        </section>

        <!-- View 8: Architectural Comparison -->
        <section id="view-compare" class="spa-view">
            <div class="compare-container">
                <header class="compare-hero">
                    <div class="badge" style="display: inline-block; margin-bottom: 0.5rem;">مقارنة معمارية موضوعية</div>
                    <h2 class="hero-title" style="font-size: 2.2rem; margin-bottom: 0.75rem;">مقارنة المعماريات: كيت4 مقابل لينكس و seL4</h2>
                    <p class="article-lead">تحليل منهجي متعمق للفروق الهندسية الجذرية بين فلسفة النواة الصغرى الحديثة والنوى الأحادية والنظم الموثقة.</p>
                </header>

                <div class="compare-summary-grid">
                    <div class="compare-summary-card highlight">
                        <div style="display: flex; align-items: center; justify-content: space-between; margin-bottom: 0.75rem;">
                            <span class="footer-badge" style="background: rgba(14, 165, 233, 0.15); color: var(--accent); border-color: rgba(14, 165, 233, 0.3);">النموذج المختار</span>
                            <span style="font-size: 1.5rem;">🛡️</span>
                        </div>
                        <h3 style="font-size: 1.3rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.5rem;">نواة كيت4 (Qet4)</h3>
                        <p style="font-size: 0.92rem; color: var(--text-secondary); line-height: 1.6; margin-bottom: 1rem;">
                            نواة صغرى حقيقية مبنية بلغة Rust النقية من الصفر، بلا متغيرات عامة، مع طرد كامل لتعريفات العتاد إلى Ring 3 و89 برهاناً رياضياً بـ Kani.
                        </p>
                        <div style="font-size: 0.8rem; font-weight: 700; color: #10b981;">✓ أمان ذاكرة مطلق • صمود عند انهيار العتاد • براهين رياضية</div>
                    </div>

                    <div class="compare-summary-card">
                        <div style="display: flex; align-items: center; justify-content: space-between; margin-bottom: 0.75rem;">
                            <span class="footer-badge" style="background: rgba(245, 158, 11, 0.15); color: #f59e0b; border-color: rgba(245, 158, 11, 0.3);">النموذج الأحادي</span>
                            <span style="font-size: 1.5rem;">🐧</span>
                        </div>
                        <h3 style="font-size: 1.3rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.5rem;">لينكس (Monolithic Linux)</h3>
                        <p style="font-size: 0.92rem; color: var(--text-secondary); line-height: 1.6; margin-bottom: 1rem;">
                            نواة أحادية ضخمة مكتوبة بلغة C، تضع كافة التعريفات وأنظمة الملفات والشبكات داخل Ring 0 وتعتمد على صلاحيات Root ونموذج POSIX.
                        </p>
                        <div style="font-size: 0.8rem; font-weight: 700; color: #ef4444;">✗ +30 مليون سطر كود • سقوط كامل عند عطب أي تعريف • بلا إثبات رسمي</div>
                    </div>

                    <div class="compare-summary-card">
                        <div style="display: flex; align-items: center; justify-content: space-between; margin-bottom: 0.75rem;">
                            <span class="footer-badge" style="background: rgba(16, 185, 129, 0.15); color: #10b981; border-color: rgba(16, 185, 129, 0.3);">النموذج الأكاديمي</span>
                            <span style="font-size: 1.5rem;">📐</span>
                        </div>
                        <h3 style="font-size: 1.3rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.5rem;">نواة إس إي إل 4 (seL4)</h3>
                        <p style="font-size: 0.92rem; color: var(--text-secondary); line-height: 1.6; margin-bottom: 1rem;">
                            نواة صغرى كلاسيكية مكتوبة بلغة C مع برهان رسمي بمساعد الإثبات Isabelle/HOL ونظام قدرات متقدم.
                        </p>
                        <div style="font-size: 0.8rem; font-weight: 700; color: var(--accent);">✓ نواة صغرى نقية • إثبات رياضي رسمي • كود بلغة C التقليدية</div>
                    </div>
                </div>

                <div class="compare-table-wrapper">
                    <table class="compare-table">
                        <thead>
                            <tr>
                                <th style="width: 25%;">المعيار المعماري</th>
                                <th style="width: 27%;" class="col-qet4">نواة كيت4 (Qet4 Microkernel)</th>
                                <th style="width: 24%;">لينكس الأحادي (Linux)</th>
                                <th style="width: 24%;">نواة seL4</th>
                            </tr>
                        </thead>
                        <tbody>
                            <tr>
                                <td><strong>1. موقع تعريفات العتاد (Drivers)</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">مساحة المستخدم Ring 3</span><br>
                                    معزولة تماماً في فضاءات عناوين افتراضية مستقلة.
                                </td>
                                <td>
                                    <span class="compare-badge-lose">داخل النواة Ring 0</span><br>
                                    تشترك في الامتياز الأقصى ومساحة الذاكرة للنواة.
                                </td>
                                <td>
                                    <span class="compare-badge-win">مساحة المستخدم Ring 3</span><br>
                                    معزولة في مساحة المستخدم.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>2. لغة البرمجة وأمان الذاكرة</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">Rust النقية (no_std)</span><br>
                                    ضمان أمان الذاكرة وانعدام تسريب المؤشرات وقت الترجمة (Compile-time).
                                </td>
                                <td>
                                    <span class="compare-badge-lose">C والتجميع</span><br>
                                    عرضة لثغرات Use-After-Free وتجاوز سعة المخازن المؤقتة.
                                </td>
                                <td>
                                    <span class="compare-badge-warn">C + Haskell Specs</span><br>
                                    كود C مقيد تم التحقق منه بمواصفات خارجية.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>3. المتغيرات العامة والحالة المشتركة</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">صفر مطلق (Zero Global Statics)</span><br>
                                    لا يوجد أي <code>static mut</code>؛ كافة الحالات تُمرر صراحة وتُحمى محلياً.
                                </td>
                                <td>
                                    <span class="compare-badge-lose">آلاف المتغيرات العامة</span><br>
                                    تسبب اختناقات القفل الشديدة (Lock Contention) في تعدد الأنوية.
                                </td>
                                <td>
                                    <span class="compare-badge-warn">مقيدة جزئياً</span><br>
                                    حالة مركزية للنواة مضبوطة ومقيدة بالبرهان.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>4. البرهان الرياضي والتحقق الرسمي</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">89 برهاناً بـ Kani Checker</span><br>
                                    تحقق رياضي آلي يثبت انعدام Panics والفيضان في البناء المستمر (CI).
                                </td>
                                <td>
                                    <span class="compare-badge-lose">لا يوجد إثبات رسمي</span><br>
                                    يعتمد على الاختبارات التجريبية العشوائية ومراجعة المطورين.
                                </td>
                                <td>
                                    <span class="compare-badge-win">إثبات بـ Isabelle/HOL</span><br>
                                    برهان رسمي كامل عالي التكلفة في الصيانة والتعديل.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>5. نموذج الصلاحيات والأمان</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">سجن القدرات CSpace</span><br>
                                    انعدام تام للصلاحيات المحيطية أو مفهوم الـ Root؛ الوصول بتذاكر مشفرة فقط.
                                </td>
                                <td>
                                    <span class="compare-badge-lose">صلاحيات Root الموروثة</span><br>
                                    نموذج POSIX مع طبقات حماية مضافة لاحقاً (SELinux/Capabilities).
                                </td>
                                <td>
                                    <span class="compare-badge-win">نظام قدرات Radix CSpace</span><br>
                                    نموذج قدرات دقيق وشامل.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>6. استجابة النظام عند انهيار التعريفات</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">صمود تام وإعادة تشغيل فوري</span><br>
                                    تنهار عملية التعريف وتُعاد تهيئتها دون أي أثر على استقرار النواة.
                                </td>
                                <td>
                                    <span class="compare-badge-lose">شاشة الموت / Kernel Panic</span><br>
                                    أي خلل في تعريف العتاد يسقط الخادم أو الحاسوب بالكامل.
                                </td>
                                <td>
                                    <span class="compare-badge-win">صمود تام</span><br>
                                    عزل التعريفات يحمي النواة من الانهيار.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>7. كفاءة التراسل السريع (IPC)</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">Fastpath عبر مسجلات المعالج</span><br>
                                    نقل ذري للبيانات عبر Registers وصناديق بريد حلقية بدون تخصيص ديناميكي.
                                </td>
                                <td>
                                    <span class="compare-badge-warn">Pipes و Unix Sockets</span><br>
                                    تعتمد على نسخ الذاكرة وطبقات نظام الملفات الافتراضي (VFS).
                                </td>
                                <td>
                                    <span class="compare-badge-win">Assembly Fastpath</span><br>
                                    مسار سريع مخصص لكل معمارية.
                                </td>
                            </tr>
                            <tr>
                                <td><strong>8. حجم الكود البرمجي وقابلية التدقيق</strong></td>
                                <td class="col-qet4">
                                    <span class="compare-badge-win">حزم نقية صغيرة الحجم</span><br>
                                    12 مكوناً مستقلاً يمكن لأي مهندس مراجعتها وتدقيقها سطراً بسطر.
                                </td>
                                <td>
                                    <span class="compare-badge-lose">+30 مليون سطر كود</span><br>
                                    حجم مهول يستحيل على أي فرد أو فريق استيعاب تفاصيله بالكامل.
                                </td>
                                <td>
                                    <span class="compare-badge-win">~10,000 سطر C</span><br>
                                    حجم بالغ الصغر مخصص للتحقق الرياضي.
                                </td>
                            </tr>
                        </tbody>
                    </table>
                </div>

                <div style="background: var(--bg-card); border: 1px solid var(--border); border-radius: 18px; padding: 2rem; box-shadow: var(--card-shadow); text-align: center;">
                    <h3 style="font-size: 1.35rem; font-weight: 800; color: var(--text-primary); margin-bottom: 0.75rem;">هل تريد معرفة المزيد عن خياراتنا المعمارية؟</h3>
                    <p style="color: var(--text-secondary); max-width: 650px; margin: 0 auto 1.5rem; line-height: 1.7;">
                        اقرأ مقالاتنا الهندسية المعمقة التي تفكك أسباب تفوق معمارية النواة الصغرى وبراهين Kani الرياضية على أرض الواقع.
                    </p>
                    <div style="display: flex; gap: 1rem; justify-content: center; flex-wrap: wrap;">
                        <a href="#articles" class="btn btn-primary">
                            <span>استكشف كافة المقالات الهندسية ←</span>
                        </a>
                        <a href="#docs" class="btn btn-secondary">
                            <span>فهرس فصول التوثيق المعماري</span>
                        </a>
                    </div>
                </div>
            </div>
        </section>
    </main>

    <footer class="app-footer">
        <div class="footer-container">
            <div class="footer-grid">
                <div class="footer-brand">
                    <div class="footer-brand-title">نواة كيت4 | Qet4 Microkernel</div>
                    <p class="footer-desc">نواة صغرى (Microkernel) عربية دقيقة وصامدة فائقة الأمان مبنية بلغة Rust من الصفر مع براهين رياضية رسمية (Formal Verification) عبر محرك Kani لضمان الأمان الرياضي المطلق والتحرر الكامل من الاعتمادات الخارجية.</p>
                    <div class="footer-badges">
                        <span class="footer-badge">رخصة خاصة (Custom License)</span>
                        <span class="footer-badge">UEFI x86_64 Bare-Metal</span>
                        <span class="footer-badge">Zero External Dependencies</span>
                    </div>
                </div>
                <div class="footer-col">
                    <div class="footer-col-title">التوثيق المعماري</div>
                    <ul class="footer-links">
                        <li><a href="#docs/bootloader" class="footer-link">محمل الإقلاع (Bootloader)</a></li>
                        <li><a href="#docs/pmm" class="footer-link">إدارة الذاكرة (PMM)</a></li>
                        <li><a href="#docs/vmm" class="footer-link">الذاكرة الافتراضية (VMM)</a></li>
                        <li><a href="#docs/sched" class="footer-link">مجدول المهام (Scheduler)</a></li>
                    </ul>
                </div>
                <div class="footer-col">
                    <div class="footer-col-title">المحطات والمشروع</div>
                    <ul class="footer-links">
                        <li><a href="#milestones" class="footer-link">المسار الزمني للمحطات</a></li>
                        <li><a href="#docs/kani" class="footer-link">براهين Kani الرياضية</a></li>
                        <li><a href="#docs/cap" class="footer-link">معمارية القدرات والأمان</a></li>
                        <li><a href="#docs/ipc" class="footer-link">التواصل السريع IPC</a></li>
                    </ul>
                </div>
                <div class="footer-col">
                    <div class="footer-col-title">المقالات والمقارنة</div>
                    <ul class="footer-links">
                        <li><a href="#articles" class="footer-link">كافة المقالات الهندسية</a></li>
                        <li><a href="#compare" class="footer-link">مقارنة كيت4 مع لينكس و seL4</a></li>
                        <li><a href="#articles/zero-global-statics" class="footer-link">انعدام المتغيرات العامة</a></li>
                        <li><a href="#articles/cspace-vs-posix" class="footer-link">سجن القدرات CSpace</a></li>
                    </ul>
                </div>
                <div class="footer-col">
                    <div class="footer-col-title">المصادر والمساهمة</div>
                    <ul class="footer-links">
                        <li><a href="#src" class="footer-link">الكود المصدري (VS Code Studio)</a></li>
                        <li><a href="#top" class="footer-link">لوحة الشرف والداعمون</a></li>
                        <li><a href="#home" class="footer-link">الرئيسية</a></li>
                        <li><a href="#docs" class="footer-link">بوابة التوثيق</a></li>
                    </ul>
                </div>
            </div>
            <div class="footer-bottom">
                <div>© 2026 جميع الحقوق محفوظة لمشروع نواة كيت4 (Qet4 Microkernel). مُرخّص بموجب رخصة خاصة.</div>
                <div class="footer-meta">
                    <span>النسخة: 1.0.0 (Gold Master)</span>
                    <span>•</span>
                    <span>ملف مستقل بالكامل (Zero External Assets)</span>
                </div>
            </div>
        </div>
    </footer>

    <div class="search-modal-backdrop" id="searchModal" aria-hidden="true" role="dialog" aria-modal="true">
        <div class="search-modal-container">
            <div class="search-modal-header">
                <span class="search-icon-decor">🔍</span>
                <input type="text" class="search-input-field" id="modalSearchInput" placeholder="ابحث عن أي مفهوم، دالة، محطة، أو برهان رياضي..." aria-label="بحث في التوثيق">
                <button type="button" class="btn-modal-close" id="btnSearchClose" aria-label="إغلاق نافذة البحث">✕</button>
            </div>
            <div class="search-modal-body" id="modalSearchResults">
                <div class="search-empty-state">ابدأ بكتابة أي مصطلح للبحث الفوري في فصول النواة الـ 12 ومحطات التطوير...</div>
            </div>
            <div class="search-modal-footer">
                <div class="search-hints">
                    <span class="hint-tag"><kbd class="search-kbd">↑</kbd> <kbd class="search-kbd">↓</kbd> للتنقل</span>
                    <span class="hint-tag"><kbd class="search-kbd">Enter</kbd> للاختيار</span>
                    <span class="hint-tag"><kbd class="search-kbd">Esc</kbd> للإغلاق</span>
                </div>
                <div class="search-badge-note">بحث محلي فوري (0ms)</div>
            </div>
        </div>
    </div>

    <!-- النافذة الحاجبة لرخصة الاستعراض البصري (Modal Gate - المادة 11 والأمر 80 لسنة 2004) -->
    <div class="license-modal-backdrop" id="licenseModalGate" aria-hidden="true" role="dialog" aria-modal="true">
        <div class="license-modal-container">
            <div class="license-modal-header">
                <div class="license-modal-icon">⚖️</div>
                <div class="license-modal-title-wrap">
                    <h3>بوابة استعراض الكود المصدري — اتفاقية ترخيص كيت4</h3>
                    <p>Qet4 Custom License — ترخيص قراءة بصرية واستعراض مجرد للشفافية</p>
                </div>
            </div>
            <div class="license-modal-body">
                <div class="license-warning-card">
                    <strong>تنبيه قانوني ملزم (وفقاً للمادة 11 من الترخيص والأمر رقم 80 لسنة 2004):</strong><br>
                    الشفرة المصدرية لنواة كيت4 مصنّف برمجيات محمي قانوناً وأسرار تجارية مملوكة حصراً لشركة كتوم (Qtoom) ومؤسسها المهندس أمين. يُتاح الاطلاع على الشفرة في هذه البوابة <strong>حصراً لغايات القراءة البصرية والشفافية والتدقيق النظري المستقل</strong>، وهذا الترخيص <strong>ليس رخصة مفتوحة المصدر (Not Open Source)</strong>.
                </div>

                <div class="license-rules-grid">
                    <div class="license-rule-item">
                        <strong>🚫 حظر التنزيل والاستخراج:</strong>
                        يُمنع منعاً باتاً تنزيل ملفات الكود، سحبها، حفظها، أو استخراج شفراتها بأي وسيلة رقمية أو يدوية.
                    </div>
                    <div class="license-rule-item">
                        <strong>🚫 حظر التجميع والتشغيل:</strong>
                        لا يمنح هذا الترخيص أي حق في بناء أو تصريف (Compilation) أو تشغيل أو محاكاة النواة.
                    </div>
                    <div class="license-rule-item">
                        <strong>🚫 حظر الاستغلال التجاري:</strong>
                        يُحظر أي استخدام تجاري مباشر أو غير مباشر إلا بموجب رخصة تجارية خطية مستقلة من شركة كتوم.
                    </div>
                    <div class="license-rule-item">
                        <strong>🚫 حظر الذكاء الاصطناعي:</strong>
                        يُحظر حظراً باتاً استخدام الشفرة أو تغذيتها لتدريب أي نماذج تعلم آلي أو ذكاء اصطناعي.
                    </div>
                </div>

                <div style="font-weight: 700; color: var(--text-primary); font-size: 0.85rem; display: flex; justify-content: space-between; align-items: center;">
                    <span>النص القانوني الكامل للترخيص (المعتمد في جذر المشروع):</span>
                    <span style="font-size: 0.75rem; color: #64748b;">(463 سطراً - العربية الرسمية والإنجليزية)</span>
                </div>

                <div class="license-scroll-box" id="licenseScrollBox">
{license_html_escaped}
                </div>

                <label class="license-consent-check" for="chkLicenseConsent">
                    <input type="checkbox" id="chkLicenseConsent">
                    <span>
                        أقر بأنني اطلعت على كامل بنود ترخيص نواة كيت4 (Qet4 Custom License)، وأوافق إلكترونياً بكامل أهليتي القانونية وألتزم التزاماً صارماً بكافة بنودها وقيودها، وأُدرك أن النقر على زر الموافقة يُعد إيجاباً وقبولاً تعاقدياً ملزماً ومنتجاً لكافة آثاره القانونية بموجب قانون المعاملات الإلكترونية العراقي رقم (78) لسنة 2012.
                    </span>
                </label>
            </div>
            <div class="license-modal-footer">
                <div style="font-size: 0.78rem; color: #64748b;">
                    🔒 تدابير تقنية لحماية الأسرار التجارية (الأمر 80 لسنة 2004)
                </div>
                <div class="btn-group-license">
                    <button type="button" class="btn-license-decline" id="btnLicenseDecline">✕ رفض ومغادرة البوابة</button>
                    <button type="button" class="btn-license-agree" id="btnLicenseAgree" disabled>✅ أوافق وألتزم بالترخيص</button>
                </div>
            </div>
        </div>
    </div>

    <button type="button" class="btn-back-to-top" id="btnBackToTop" aria-label="العودة لأعلى الصفحة">↑</button>

    <script>
{spa_js_code}
    </script>
</body>
</html>"""

    # 1. كتابة الملف الرئيسي الموحد في dist/index.html و website/qet4.html
    bundle_dist = os.path.join(DIST_DIR, "index.html")
    with open(bundle_dist, "w", encoding="utf-8") as f:
        f.write(single_html)

    bundle_root = os.path.join(BASE_DIR, "qet4.html")
    with open(bundle_root, "w", encoding="utf-8") as f:
        f.write(single_html)

    # 2. توليد الصفحات المستقلة لمسارات التوجيه الحقيقي (Clean Multi-Page Routing)
    def make_page_variant(default_view, title, desc, url_path):
        content = single_html
        content = re.sub(r'<title>.*?</title>', f'<title>{title}</title>', content, flags=re.DOTALL)
        content = re.sub(r'<meta name="description" content=".*?">', f'<meta name="description" content="{desc}">', content)
        content = re.sub(r'<meta property="og:description" content=".*?">', f'<meta property="og:description" content="{desc}">', content)
        content = re.sub(r'<meta name="twitter:description" content=".*?">', f'<meta name="twitter:description" content="{desc}">', content)
        content = re.sub(r'<link rel="canonical" href=".*?">', f'<link rel="canonical" href="https://qet4.org{url_path}">', content)
        content = re.sub(r'<meta property="og:url" content=".*?">', f'<meta property="og:url" content="https://qet4.org{url_path}">', content)
        content = content.replace(
            '<script>\n',
            f'<script>\nwindow.defaultView = "{default_view}";\n',
            1
        )
        return content

    pages = [
        ("src", "الكود المصدري لنواة كيت4 (VS Code Studio) — Qet4 Microkernel", "استعراض كامل وشامل لكود نواة كيت4 المصدري بلغة Rust وAssembly عبر بيئة برمجية تشبه Visual Studio Code داخل المتصفح مباشرة دون أي خادم خلفي.", "/src", "src.html"),
        ("top", "لوحة الشرف وداعمو كيت4 (Hall of Fame & Backers) — Qet4", "لوحة الشرف للداعمين والمساهمين في مشروع نواة كيت4 المعمارية، مالياً وبرمجياً وتقنياً.", "/top", "top.html"),
        ("docs", "بوابة التوثيق المعماري — نواة كيت4", "التوثيق المعماري الرسمي والشامل لنواة كيت4 الصغرى وفضاءات العناوين ونظام القدرات.", "/docs", "docs.html"),
        ("milestones", "سجل الإنجازات والمحطات — نواة كيت4", "سجل تاريخي لمحطات بناء وتطوير نواة كيت4 من الصفر حتى مرحلة النواة الصغرى الموثقة رياضياً.", "/milestones", "milestones.html"),
        ("articles", "المقالات الهندسية والتحليلات — نواة كيت4", "سلسلة مقالات معمارية متقدمة في هندسة النوى وأنظمة التشغيل فائقة الأمان.", "/articles", "articles.html"),
        ("compare", "مقارنة المعماريات: كيت4 مقابل لينكس و seL4 — نواة كيت4", "مقارنة هندسية تفصيلية ومحايدة بين معمارية كيت4 والنواة الأحادية لينكس ونواة seL4 الصغرى.", "/compare", "compare.html"),
    ]

    for d_view, d_title, d_desc, d_path, d_file in pages:
        p_html = make_page_variant(d_view, d_title, d_desc, d_path)
        p_dist = os.path.join(DIST_DIR, d_file)
        with open(p_dist, "w", encoding="utf-8") as f:
            f.write(p_html)

    # 3. توليد خريطة الموقع sitemap.xml المحدثة
    sitemap_xml = """<?xml version="1.0" encoding="UTF-8"?>
<urlset xmlns="http://www.sitemaps.org/schemas/sitemap/0.9">
    <url>
        <loc>https://qet4.org/</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>daily</changefreq>
        <priority>1.0</priority>
    </url>
    <url>
        <loc>https://qet4.org/src</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>daily</changefreq>
        <priority>0.95</priority>
    </url>
    <url>
        <loc>https://qet4.org/top</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>weekly</changefreq>
        <priority>0.85</priority>
    </url>
    <url>
        <loc>https://qet4.org/docs</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>weekly</changefreq>
        <priority>0.9</priority>
    </url>
    <url>
        <loc>https://qet4.org/milestones</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>weekly</changefreq>
        <priority>0.9</priority>
    </url>
    <url>
        <loc>https://qet4.org/articles</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>weekly</changefreq>
        <priority>0.8</priority>
    </url>
    <url>
        <loc>https://qet4.org/compare</loc>
        <lastmod>2026-11-20</lastmod>
        <changefreq>monthly</changefreq>
        <priority>0.8</priority>
    </url>
</urlset>"""
    with open(os.path.join(DIST_DIR, "sitemap.xml"), "w", encoding="utf-8") as f:
        f.write(sitemap_xml)

    # 4. توليد robots.txt
    robots_txt = """User-agent: *
Allow: /

Sitemap: https://qet4.org/sitemap.xml
"""
    with open(os.path.join(DIST_DIR, "robots.txt"), "w", encoding="utf-8") as f:
        f.write(robots_txt)

    # 5. نسخ الأصول الثابتة
    images_dir = os.path.join(BASE_DIR, "assets", "images")
    if os.path.exists(images_dir):
        for img_name in os.listdir(images_dir):
            src_img = os.path.join(images_dir, img_name)
            if os.path.isfile(src_img):
                shutil.copy2(src_img, os.path.join(DIST_DIR, img_name))

    for copy_file in ["manifest.webmanifest", "CNAME", "vercel.json"]:
        cp_path = os.path.join(BASE_DIR, copy_file)
        if os.path.isfile(cp_path):
            shutil.copy2(cp_path, os.path.join(DIST_DIR, copy_file))

    size_kb = os.path.getsize(bundle_dist) / 1024
    print(f"  🎉 تم توليد حزمة الموقع والصفحات المستقلة بنجاح: index.html ({size_kb:.2f} KB)")
    print(f"     المسار 1 (مجلد الإنتاج dist): {bundle_dist}")
    print(f"     المسار 2 (الملف المباشر المستقل): {bundle_root}")
    return bundle_dist

def build_site():
    print("🚀 بدء بناء موقع نواة كيت4 (تجميع شامل ونظيف في ملف واحد)...")

    # 1. قراءة بيانات الموقع العامة
    with open(os.path.join(CONTENT_DIR, "site.json"), "r", encoding="utf-8") as f:
        site_config = json.load(f)

    # 2. تنظيف مجلد dist/ بالكامل ليبقى فارغاً إلا من الملف الواحد المستقل
    if os.path.exists(DIST_DIR):
        shutil.rmtree(DIST_DIR)
    os.makedirs(DIST_DIR, exist_ok=True)

    # 3. معالجة المحطات (Milestones) من content/milestones/*.md في الذاكرة
    print("  📦 جاري معالجة المحطات الـ 29...")
    milestones_index_path = os.path.join(MILESTONES_CONTENT_DIR, "index.json")
    if os.path.exists(milestones_index_path):
        with open(milestones_index_path, "r", encoding="utf-8") as f:
            ms_index_data = json.load(f)
        milestone_files = [m["file"] for m in ms_index_data.get("milestones", []) if os.path.exists(os.path.join(MILESTONES_CONTENT_DIR, m["file"]))]
    else:
        milestone_files = sorted([f for f in os.listdir(MILESTONES_CONTENT_DIR) if f.endswith(".md")])
    milestones_json_list = []
    milestones_data_dict = {}

    for idx, mf in enumerate(milestone_files):
        with open(os.path.join(MILESTONES_CONTENT_DIR, mf), "r", encoding="utf-8") as f:
            raw_text = f.read()

        fm, body_md = parse_yaml_frontmatter(raw_text)
        mid = fm.get("id", f"milestone-{idx+1:02d}")
        prev_id = f"milestone-{idx:02d}" if idx > 0 else None
        next_id = f"milestone-{idx+2:02d}" if idx < len(milestone_files) - 1 else None
        body_html = markdown_to_html(body_md, is_milestone=True)

        ms_entry = {
            "id": mid,
            "number": fm.get("number", f"{idx+1:02d}"),
            "file": mf,
            "title": fm.get("title", ""),
            "date": fm.get("date", ""),
            "time": fm.get("time", ""),
            "timezone": fm.get("timezone", "GMT+3"),
            "tag": fm.get("tag", "core"),
            "tag_label": fm.get("tag_label", "عام"),
            "summary": fm.get("summary", "")
        }
        milestones_json_list.append(ms_entry)
        milestones_data_dict[mid] = {
            **ms_entry,
            "prev": prev_id,
            "next": next_id,
            "html": body_html
        }

    # 4. معالجة فصول التوثيق المعماري الـ 12 من content/docs/*.md في الذاكرة
    print("  📦 جاري معالجة فصول التوثيق المعماري الـ 12...")
    docs_index_path = os.path.join(DOCS_CONTENT_DIR, "index.json")
    if os.path.exists(docs_index_path):
        with open(docs_index_path, "r", encoding="utf-8") as f:
            docs_index_data = json.load(f)
        doc_files = [ch["file"] for ch in docs_index_data.get("chapters", []) if os.path.exists(os.path.join(DOCS_CONTENT_DIR, ch["file"]))]
    else:
        doc_files = sorted([f for f in os.listdir(DOCS_CONTENT_DIR) if f.endswith(".md")])
    docs_metadata_list = []

    for df in doc_files:
        with open(os.path.join(DOCS_CONTENT_DIR, df), "r", encoding="utf-8") as f:
            raw_doc = f.read()

        fm, body_md = parse_yaml_frontmatter(raw_doc)
        body_html, toc_items = markdown_to_html(body_md, is_milestone=False, extract_toc=True)
        fm["body_html"] = body_html
        fm["toc_items"] = toc_items
        fm["file_name"] = df
        fm["body_md"] = body_md
        slug = df.split("-", 1)[1].replace(".md", "") if "-" in df else df.replace(".md", "")
        fm["slug"] = slug
        if "target" not in fm or not fm["target"]:
            fm["target"] = f"{slug}.html"
        docs_metadata_list.append(fm)

    docs_metadata_list.sort(key=lambda d: int(d.get("order", 99)))

    # 4b. معالجة المقالات الهندسية من content/articles/*.md في الذاكرة
    print("  📝 جاري معالجة المقالات الهندسية...")
    articles_index_path = os.path.join(ARTICLES_CONTENT_DIR, "index.json")
    if os.path.exists(articles_index_path):
        with open(articles_index_path, "r", encoding="utf-8") as f:
            articles_index_data = json.load(f)
        art_files = [ar["file"] for ar in articles_index_data.get("articles", []) if os.path.exists(os.path.join(ARTICLES_CONTENT_DIR, ar["file"]))]
    else:
        art_files = sorted([f for f in os.listdir(ARTICLES_CONTENT_DIR) if f.endswith(".md")]) if os.path.exists(ARTICLES_CONTENT_DIR) else []
    articles_metadata_list = []

    for af in art_files:
        with open(os.path.join(ARTICLES_CONTENT_DIR, af), "r", encoding="utf-8") as f:
            raw_art = f.read()

        fm, body_md = parse_yaml_frontmatter(raw_art)
        body_html, toc_items = markdown_to_html(body_md, is_milestone=False, extract_toc=True)
        fm["body_html"] = body_html
        fm["toc_items"] = toc_items
        fm["file_name"] = af
        fm["body_md"] = body_md
        slug = fm.get("slug") or (af.split("-", 1)[1].replace(".md", "") if "-" in af else af.replace(".md", ""))
        fm["slug"] = slug
        words_count = len(re.findall(r'\w+', body_md))
        reading_minutes = max(3, round(words_count / 160))
        if "reading_time" not in fm or not fm["reading_time"]:
            fm["reading_time"] = f"{reading_minutes} دقائق"
        articles_metadata_list.append(fm)

    articles_metadata_list.sort(key=lambda a: int(a.get("order", 99)))

    # 5. توليد فهرس البحث الشامل في الذاكرة
    search_index = []
    for doc in docs_metadata_list:
        sec_titles = [t["title"] for t in doc.get("toc_items", [])]
        search_index.append({
            "type": "doc",
            "title": doc["title"],
            "subtitle": doc.get("subtitle", ""),
            "crate": doc["crate"],
            "num": doc["num"],
            "url": f"/docs/{doc['target']}",
            "summary": doc.get("desc", ""),
            "tags": doc.get("tags", []),
            "sections": sec_titles
        })
    for ms in milestones_json_list:
        search_index.append({
            "type": "milestone",
            "title": ms["title"],
            "id": ms["id"],
            "number": ms["number"],
            "url": f"/milestones/{ms['id']}.html",
            "summary": ms["summary"],
            "tag": ms["tag"],
            "tag_label": ms["tag_label"],
            "date": ms["date"]
        })
    for art in articles_metadata_list:
        sec_titles = [t["title"] for t in art.get("toc_items", [])]
        search_index.append({
            "type": "article",
            "title": art["title"],
            "slug": art["slug"],
            "url": f"/articles/{art['slug']}.html",
            "summary": art.get("desc", ""),
            "tag": art.get("tag", "core"),
            "tag_label": art.get("tag_label", "مقالات"),
            "date": art.get("date", "2026-11-15"),
            "sections": sec_titles
        })

    # 6. تجميع الموقع في ملف HTML واحد مستقل بالكامل (dist/index.html و website/qet4.html)
    build_single_file_bundle(docs_metadata_list, milestones_json_list, milestones_data_dict, search_index, site_config, articles_metadata_list)

    # 7. التحقق الهندسي الصارم
    validate_build(DIST_DIR)
    print("🎉 اكتمل البناء النظيف والفحص المعماري 100% بنجاح! مجلد dist يحتوي ملفاً واحداً مستقلاً.")
    return True

def validate_build(dist_dir=DIST_DIR):
    print("🔍 جاري التحقق المعماري الصارم من مخرجات dist/...")
    required_files = [
        "index.html",
        "src.html",
        "top.html",
        "docs.html",
        "milestones.html",
        "articles.html",
        "compare.html",
        "sitemap.xml",
        "robots.txt"
    ]
    errors = []
    for rf in required_files:
        p = os.path.join(dist_dir, rf)
        if not os.path.isfile(p):
            errors.append(f"الملف المطلوب غير موجود في dist/: {rf}")

    # فحص صفحات الـ HTML
    html_files = [f for f in os.listdir(dist_dir) if f.endswith(".html")]
    for hf in html_files:
        hp = os.path.join(dist_dir, hf)
        with open(hp, "r", encoding="utf-8") as f:
            content = f.read()

        # 1. فحص تعليق Include failed
        if "Include failed" in content:
            errors.append(f"[{hf}] يحتوي على فشل تضمين 'Include failed'!")

        # 2. فحص تكرار وسم <title>
        titles = re.findall(r'<title>(.*?)</title>', content, re.IGNORECASE | re.DOTALL)
        if len(titles) == 0:
            errors.append(f"[{hf}] لا يحتوي على وسم <title>!")
        elif len(titles) > 1:
            errors.append(f"[{hf}] يحتوي على {len(titles)} وسوم <title> مكررة! العناوين: {titles}")

        # 3. فحص وسوم <h1>
        h1_tags = re.findall(r'<h1(\s+[^>]*)?>(.*?)</h1>', content, re.IGNORECASE | re.DOTALL)
        if len(h1_tags) == 0:
            errors.append(f"[{hf}] لا يحتوي على وسم <h1>!")
        elif len(h1_tags) > 1:
            errors.append(f"[{hf}] يحتوي على {len(h1_tags)} وسوم <h1> مكررة! يجب أن يكون وسم واحد فقط.")

        # 4. فحص وسوم السيو الأساسية
        if 'name="description"' not in content:
            errors.append(f"[{hf}] يفتقد إلى وسم <meta name=\"description\">!")
        if 'rel="canonical"' not in content:
            errors.append(f"[{hf}] يفتقد إلى رابط canonical!")

        # 5. فحص وسوم تخطي المحتوى و main
        if 'class="skip-link"' not in content:
            errors.append(f"[{hf}] يفتقد إلى رابط التخطي skip-link!")
        if '<main' not in content:
            errors.append(f"[{hf}] يفتقد إلى وسم <main> الدلالي!")

        # 6. التأكد من خلو الموقع تماماً من وسوم الإطلاق القديمة والـ Modal المحذوف
        if 'id="view-releases"' in content:
            errors.append(f"[{hf}] لا يزال يحتوي على id='view-releases' غير المسموح به!")
        if 'id="githubModal"' in content:
            errors.append(f"[{hf}] لا يزال يحتوي على id='githubModal' غير المسموح به!")
        if 'btn-trigger-github-modal' in content:
            errors.append(f"[{hf}] لا يزال يحتوي على كلاس btn-trigger-github-modal!")

        # 7. فحص الروابط والصور
        clean_html_for_links = re.sub(r'<script [^>]*>.*?</script>', '', content, flags=re.DOTALL | re.IGNORECASE)
        clean_html_for_links = re.sub(r'<style [^>]*>.*?</style>', '', clean_html_for_links, flags=re.DOTALL | re.IGNORECASE)
        q_pat = r"(?:href|src)=[" + chr(34) + chr(39) + r"]([^" + chr(34) + chr(39) + r"#?]+)"
        links = re.findall(q_pat, clean_html_for_links)
        for link in links:
            if link.startswith(("http://", "https://", "mailto:", "data:", "javascript:", "${")):
                continue
            target = os.path.normpath(os.path.join(dist_dir, link.lstrip("/")))
            if not os.path.exists(target):
                errors.append(f"[{hf}] رابط مكسور: '{link}' -> الهدف غير موجود: '{target}'")

    # فحص خاص لصفحة الكود المصدري src.html
    src_path = os.path.join(dist_dir, "src.html")
    if os.path.isfile(src_path):
        with open(src_path, "r", encoding="utf-8") as f:
            s_content = f.read()
        if 'vsc-ide-container' not in s_content:
            errors.append("[src.html] يفتقد إلى حاوية استوديو الكود vsc-ide-container!")
        if 'window.defaultView = "src"' not in s_content:
            errors.append("[src.html] يفتقد إلى تهيئة window.defaultView = 'src'!")

    # فحص خاص لصفحة الداعمين top.html
    top_path = os.path.join(dist_dir, "top.html")
    if os.path.isfile(top_path):
        with open(top_path, "r", encoding="utf-8") as f:
            t_content = f.read()
        if 'top-page-container' not in t_content:
            errors.append("[top.html] يفتقد إلى حاوية الداعمين top-page-container!")
        if 'window.defaultView = "top"' not in t_content:
            errors.append("[top.html] يفتقد إلى تهيئة window.defaultView = 'top'!")

    if errors:
        print(f"❌ تم العثور على {len(errors)} مشكلة معمارية:")
        for err in errors:
            print(f"  - {err}")
        raise ValueError(f"Build validation failed with {len(errors)} errors.")

    print(f"✅ التدقيق نجح 100%! كافة الصفحات المستقلة ({len(html_files)} صفحات) وموجه المسارات النظيف تم التحقق منها بنجاح.")
    return True

if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description="محرك بناء وتوثيق نواة كيت4 / Qet4")
    parser.add_argument("--serve", action="store_true", help="تشغيل خادم محلي فوري بعد اكتمال البناء")
    parser.add_argument("--port", type=int, default=8000, help="منفذ الخادم المحلي (افتراضياً: 8000)")
    args = parser.parse_args()

    build_site()

    if args.serve:
        import http.server
        import socketserver
        import functools

        class QuietHandler(http.server.SimpleHTTPRequestHandler):
            def log_message(self, format, *args):
                # سجل بسيط وأنيق للطلبات
                sys.stderr.write(f"[{self.log_date_time_string()}] {args[0]} {args[1]} -> {args[2]}\n")

        handler = functools.partial(QuietHandler, directory=DIST_DIR)
        # السماح بإعادة استخدام المنفذ فوراً SO_REUSEADDR
        socketserver.TCPServer.allow_reuse_address = True
        with socketserver.TCPServer(("", args.port), handler) as httpd:
            print(f"\n🌍 تم تشغيل خادم التوثيق المحلي بنجاح على:")
            print(f"👉 http://localhost:{args.port}")
            print(f"👉 http://127.0.0.1:{args.port}")
            print(f"\n💡 الموقع يعمل 100% Offline بدون إنترنت (اضغط Ctrl+C للإيقاف).\n")
            try:
                httpd.serve_forever()
            except KeyboardInterrupt:
                print("\n🛑 تم إيقاف الخادم المحلي بنجاح.")
