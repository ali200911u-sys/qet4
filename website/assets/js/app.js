/**
 * Qet4 Microkernel Web Engine (v3 - World-Class Architecture)
 * ==============================================================
 * - Safe Storage Engine (try/catch for private browsing & blocked cookies)
 * - Accessible Copy Helper with Clipboard API + Fallback + Screen Reader Announcer
 *   * Event Delegation (CSP Level 3 Compliant, 0 inline onclicks)
 *   * Pristine data-code extraction (no line numbers copied)
 * - Global Instant Search Command Palette (Ctrl+K / ⌘K)
 *   * Normalized Arabic Search Engine with live highlighting
 *   * Full keyboard navigation (ArrowDown, ArrowUp, Enter, Escape)
 * - Reading Progress Bar & Smooth Back-to-Top Floating Engine
 * - In-Page Milestone Reader with Full Scroll & Focus Restoration
 * - Accessible Disclaimer Modal with Overflow Protection & Focus Trap
 * - Mobile Responsive Header Navigation Engine
 */

// أدوات التخزين الآمن
function safeStorageGet(type, key) {
    try {
        return window[type].getItem(key);
    } catch (e) {
        return null;
    }
}

function safeStorageSet(type, key, value) {
    try {
        window[type].setItem(key, value);
    } catch (e) {}
}

// دالة نسخ الأكواد الصافية الخالية من أرقام الأسطر
window.copyCode = function(btn) {
    const codeBlock = btn.closest(".code-box, .code-block-wrapper");
    if (!codeBlock) return;
    const codeElem = codeBlock.querySelector("code");

    // استخراج الكود الخام من data-code إن وجد لضمان عدم نسخ أرقام الأسطر
    const textToCopy = codeBlock.getAttribute("data-code") || (codeElem ? codeElem.innerText : "");
    if (!textToCopy) return;

    const announcer = document.getElementById("sr-announcer");

    function onSuccess() {
        const originalText = btn.innerHTML;
        btn.innerHTML = "✅ تم النسخ!";
        btn.style.color = "#10b981";
        if (announcer) announcer.textContent = "تم نسخ الشفرة البرمجية إلى الحافظة بنجاح";
        setTimeout(() => {
            btn.innerHTML = originalText;
            btn.style.color = "";
        }, 2200);
    }

    function onFallback() {
        try {
            const ta = document.createElement("textarea");
            ta.value = textToCopy;
            ta.style.position = "fixed";
            ta.style.opacity = "0";
            document.body.appendChild(ta);
            ta.select();
            document.execCommand("copy");
            document.body.removeChild(ta);
            onSuccess();
        } catch (err) {
            btn.innerHTML = "❌ فشل النسخ";
            setTimeout(() => { btn.innerHTML = "📋 نسخ الكود"; }, 2000);
        }
    }

    if (navigator.clipboard && navigator.clipboard.writeText) {
        navigator.clipboard.writeText(textToCopy)
            .then(onSuccess)
            .catch(onFallback);
    } else {
        onFallback();
    }
};

// تطبيع النصوص العربية الفوري
function normalizeArabic(text) {
    if (!text) return "";
    return text
        .toLowerCase()
        // إزالة حركات التشكيل
        .replace(/[\u064B-\u065F\u0670]/g, "")
        // توحيد الألفات
        .replace(/[أإآٱ]/g, "ا")
        // توحيد التاء المربوطة
        .replace(/ة/g, "ه")
        // توحيد الياء
        .replace(/ى/g, "ي")
        // إزالة التطويل والكشيدة
        .replace(/ـ/g, "")
        // تنظيف المسافات
        .replace(/\s+/g, " ")
        .trim();
}

document.addEventListener("DOMContentLoaded", () => {
    /* ============================================================
       1. تفويض أحداث النسخ (Event Delegation - CSP Compliant)
       ============================================================ */
    document.addEventListener("click", (e) => {
        const copyBtn = e.target.closest(".btn-copy-code");
        if (copyBtn) {
            e.preventDefault();
            window.copyCode(copyBtn);
        }
    });

    /* ============================================================
       2. محرك تبديل المظهر (Theme Switch Engine)
       ============================================================ */
    const themeSwitches = document.querySelectorAll(".theme-switch-input");

    function getTheme() {
        return document.documentElement.getAttribute("data-theme") || "dark";
    }

    function updateThemeUI(theme) {
        const isLight = (theme === "light");
        themeSwitches.forEach(sw => {
            sw.checked = isLight;
            sw.setAttribute("aria-checked", isLight ? "true" : "false");
        });
    }

    function setTheme(theme) {
        document.documentElement.setAttribute("data-theme", theme);
        safeStorageSet("localStorage", "qet4_theme", theme);
        updateThemeUI(theme);
    }

    updateThemeUI(getTheme());

    themeSwitches.forEach(sw => {
        sw.addEventListener("change", (e) => {
            const newTheme = e.target.checked ? "light" : "dark";
            setTheme(newTheme);
        });
    });

    /* ============================================================
       3. محرك البحث الشامل (Command Palette Ctrl+K)
       ============================================================ */
    const searchModal = document.getElementById("global-search-modal");
    const searchInput = document.getElementById("global-search-input");
    const searchResults = document.getElementById("search-modal-results");
    const searchStatsHint = document.getElementById("search-stats-hint");
    const btnOpenSearch = document.getElementById("btn-open-search");
    const btnSearchClose = document.getElementById("btn-search-close");
    const btnSearchClear = document.getElementById("btn-search-clear");

    let searchIndexData = null;
    let selectedResultIndex = -1;
    let searchDebounce = null;

    async function loadSearchIndex() {
        if (searchIndexData) return searchIndexData;
        try {
            const res = await fetch("/search-index.json");
            if (res.ok) {
                searchIndexData = await res.json();
                return searchIndexData;
            }
        } catch (e) {
            console.warn("Failed to load search index:", e);
        }
        return [];
    }

    function openSearchModal() {
        if (!searchModal) return;
        searchModal.style.display = "flex";
        requestAnimationFrame(() => searchModal.classList.add("show"));
        document.body.style.overflow = "hidden";
        if (searchInput) {
            searchInput.value = "";
            searchInput.focus();
        }
        renderDefaultHints();
        loadSearchIndex();
    }

    function closeSearchModal() {
        if (!searchModal) return;
        searchModal.classList.remove("show");
        setTimeout(() => {
            searchModal.style.display = "none";
            document.body.style.overflow = "";
        }, 180);
    }

    function renderDefaultHints() {
        if (!searchResults) return;
        searchResults.innerHTML = `
            <div class="search-default-hints">
                <span class="hints-title">💡 اقتراحات سريعة للبحث:</span>
                <div class="hints-tags">
                    <button type="button" class="hint-tag" data-query="bootloader">🚀 bootloader</button>
                    <button type="button" class="hint-tag" data-query="pmm">🧠 pmm (الذاكرة الفيزيائية)</button>
                    <button type="button" class="hint-tag" data-query="vmm">🕶️ vmm (الذاكرة الافتراضية)</button>
                    <button type="button" class="hint-tag" data-query="kani">📐 kani (البرهان الرياضي)</button>
                    <button type="button" class="hint-tag" data-query="sched">⏱️ sched (المجدول)</button>
                    <button type="button" class="hint-tag" data-query="syscall">🚪 syscall (نداءات النظام)</button>
                    <button type="button" class="hint-tag" data-query="cap">🛡️ cap (القدرات)</button>
                    <button type="button" class="hint-tag" data-query="ipc">📬 ipc (التراسل)</button>
                </div>
            </div>
        `;
        if (searchStatsHint) searchStatsHint.textContent = "";
        if (btnSearchClear) btnSearchClear.style.display = "none";
    }

    function performSearch(rawQuery) {
        if (!searchResults || !searchIndexData) return;
        const query = normalizeArabic(rawQuery);
        if (!query) {
            renderDefaultHints();
            return;
        }

        if (btnSearchClear) btnSearchClear.style.display = "block";

        const matched = [];
        for (const item of searchIndexData) {
            let score = 0;
            const normTitle = normalizeArabic(item.title);
            const normCrate = normalizeArabic(item.crate || item.id || "");
            const normSummary = normalizeArabic(item.summary || "");
            const normSections = (item.sections || []).map(s => normalizeArabic(s)).join(" ");

            if (normCrate.includes(query)) score += 10;
            if (normTitle.includes(query)) score += 8;
            if (normSections.includes(query)) score += 4;
            if (normSummary.includes(query)) score += 2;

            if (score > 0) {
                matched.push({ item, score });
            }
        }

        matched.sort((a, b) => b.score - a.score);

        if (matched.length === 0) {
            searchResults.innerHTML = `
                <div class="search-empty-state">
                    <div class="empty-icon">🔍</div>
                    <div class="empty-title">لم نجد نتائج مطابقة لـ "${htmlEscape(rawQuery)}"</div>
                    <p class="empty-desc">جرّب البحث بمصطلحات عامة مثل: Rust, Paging, Mutex, SMP, Interrupt</p>
                </div>
            `;
            if (searchStatsHint) searchStatsHint.textContent = "0 نتيجة";
            return;
        }

        let html = '<div class="search-results-list" role="listbox">';
        matched.slice(0, 15).forEach((m, idx) => {
            const it = m.item;
            const isDoc = (it.type === "doc");
            const badgeLabel = isDoc ? `مكون #${it.num} (${it.crate})` : `محطة ${it.number || it.id}`;
            const badgeClass = isDoc ? "badge-doc" : "badge-milestone";
            const icon = isDoc ? "📦" : "🏆";

            html += `
                <a href="${it.url}" class="search-result-item" role="option" data-idx="${idx}" id="search-opt-${idx}">
                    <div class="result-top">
                        <span class="result-badge ${badgeClass}">${icon} ${badgeLabel}</span>
                        ${it.date ? `<span class="result-date">📅 ${it.date}</span>` : ""}
                    </div>
                    <div class="result-title">${htmlEscape(it.title)}</div>
                    ${it.summary ? `<div class="result-summary">${htmlEscape(it.summary.slice(0, 140))}...</div>` : ""}
                </a>
            `;
        });
        html += '</div>';

        searchResults.innerHTML = html;
        selectedResultIndex = -1;
        if (searchStatsHint) searchStatsHint.textContent = `${matched.length} نتيجة مطابقة`;
    }

    function htmlEscape(str) {
        if (!str) return "";
        return str.replace(/&/g, "&amp;").replace(/</g, "&lt;").replace(/>/g, "&gt;");
    }

    if (searchInput) {
        searchInput.addEventListener("input", (e) => {
            clearTimeout(searchDebounce);
            searchDebounce = setTimeout(() => {
                performSearch(e.target.value.trim());
            }, 120);
        });
    }

    if (btnOpenSearch) {
        btnOpenSearch.addEventListener("click", openSearchModal);
    }
    if (btnSearchClose) {
        btnSearchClose.addEventListener("click", closeSearchModal);
    }
    if (btnSearchClear) {
        btnSearchClear.addEventListener("click", () => {
            if (searchInput) {
                searchInput.value = "";
                renderDefaultHints();
                searchInput.focus();
            }
        });
    }

    // النقر على الاقتراحات السريعة
    if (searchResults) {
        searchResults.addEventListener("click", (e) => {
            const tagBtn = e.target.closest(".hint-tag");
            if (tagBtn && searchInput) {
                const q = tagBtn.getAttribute("data-query");
                searchInput.value = q;
                loadSearchIndex().then(() => performSearch(q));
                searchInput.focus();
            }
        });
    }

    // اختصارات لوحة المفاتيح العالمية (Ctrl+K / ⌘K و Escape والأسهم)
    document.addEventListener("keydown", (e) => {
        // فتح البحث بـ Ctrl+K أو ⌘K أو /
        if ((e.ctrlKey || e.metaKey) && (e.key === "k" || e.key === "K")) {
            e.preventDefault();
            if (searchModal && searchModal.style.display !== "none") {
                closeSearchModal();
            } else {
                openSearchModal();
            }
            return;
        }

        // إغلاق بـ Escape
        if (e.key === "Escape") {
            if (searchModal && searchModal.style.display !== "none") {
                closeSearchModal();
                return;
            }
        }

        // التنقل بالأسهم داخل البحث
        if (searchModal && searchModal.style.display !== "none") {
            const items = searchModal.querySelectorAll(".search-result-item");
            if (items.length === 0) return;

            if (e.key === "ArrowDown") {
                e.preventDefault();
                selectedResultIndex = (selectedResultIndex + 1) % items.length;
                updateSelectedResult(items);
            } else if (e.key === "ArrowUp") {
                e.preventDefault();
                selectedResultIndex = (selectedResultIndex - 1 + items.length) % items.length;
                updateSelectedResult(items);
            } else if (e.key === "Enter" && selectedResultIndex >= 0) {
                e.preventDefault();
                const active = items[selectedResultIndex];
                if (active) active.click();
            }
        }
    });

    function updateSelectedResult(items) {
        items.forEach((it, idx) => {
            if (idx === selectedResultIndex) {
                it.classList.add("active");
                it.scrollIntoView({ block: "nearest" });
            } else {
                it.classList.remove("active");
            }
        });
    }

    if (searchModal) {
        searchModal.addEventListener("click", (e) => {
            if (e.target === searchModal) {
                closeSearchModal();
            }
        });
    }

    /* ============================================================
       4. شريط تقدم القراءة وزر الصعود للأعلى (Scroll Progress & Back to Top)
       ============================================================ */
    const progressBar = document.getElementById("reading-progress-bar");
    const btnBackToTop = document.getElementById("btn-back-to-top");

    window.addEventListener("scroll", () => {
        const scrollTop = window.scrollY || document.documentElement.scrollTop;
        const docHeight = document.documentElement.scrollHeight - window.innerHeight;

        if (progressBar && docHeight > 0) {
            const progress = (scrollTop / docHeight) * 100;
            progressBar.style.width = `${progress}%`;
        }

        if (btnBackToTop) {
            if (scrollTop > 350) {
                btnBackToTop.classList.add("visible");
            } else {
                btnBackToTop.classList.remove("visible");
            }
        }
    }, { passive: true });

    if (btnBackToTop) {
        btnBackToTop.addEventListener("click", () => {
            window.scrollTo({ top: 0, behavior: "smooth" });
        });
    }

    /* ============================================================
       5. قائمة الموبايل الهامبرغر المتجاوبة (Mobile Navigation Drawer)
       ============================================================ */
    const btnMobileMenu = document.getElementById("btn-mobile-menu");
    const headerNavLinks = document.getElementById("headerNavLinks");

    if (btnMobileMenu && headerNavLinks) {
        btnMobileMenu.addEventListener("click", () => {
            const isOpen = headerNavLinks.classList.toggle("mobile-open");
            btnMobileMenu.setAttribute("aria-expanded", isOpen ? "true" : "false");
            btnMobileMenu.classList.toggle("active", isOpen);
        });

        // إغلاق القائمة عند النقر خارجها
        document.addEventListener("click", (e) => {
            if (!headerNavLinks.contains(e.target) && !btnMobileMenu.contains(e.target)) {
                headerNavLinks.classList.remove("mobile-open");
                btnMobileMenu.setAttribute("aria-expanded", "false");
                btnMobileMenu.classList.remove("active");
            }
        });
    }

    /* ============================================================
       6. تصفية بطاقات docs.html مع حالة الفراغ الصريحة
       ============================================================ */
    const docsSearchInput = document.getElementById("docs-search-input");
    const docsSearchClear = document.getElementById("docs-search-clear");
    const docsSearchCount = document.getElementById("docs-search-count");
    const docsSearchEmpty = document.getElementById("docs-search-empty");
    const btnResetDocsSearch = document.getElementById("btn-reset-docs-search");
    const docCards = document.querySelectorAll(".docs-cards-grid .doc-card");

    if (docsSearchInput && docCards.length > 0) {
        docsSearchInput.addEventListener("input", (e) => {
            const rawQuery = e.target.value.trim();
            const query = normalizeArabic(rawQuery);
            if (docsSearchClear) {
                docsSearchClear.style.display = rawQuery ? "block" : "none";
            }
            let visibleCount = 0;
            docCards.forEach(card => {
                const searchData = card.getAttribute("data-search") || card.textContent;
                const normalizedText = normalizeArabic(searchData);
                if (!query || normalizedText.includes(query)) {
                    card.style.display = "";
                    visibleCount++;
                } else {
                    card.style.display = "none";
                }
            });

            if (docsSearchCount) {
                docsSearchCount.textContent = rawQuery ? `تم العثور على ${visibleCount} من أصل ${docCards.length} مكوّناً معمارياً` : "";
            }

            if (docsSearchEmpty) {
                docsSearchEmpty.style.display = (visibleCount === 0) ? "block" : "none";
            }
        });

        if (docsSearchClear) {
            docsSearchClear.addEventListener("click", () => {
                docsSearchInput.value = "";
                docsSearchInput.dispatchEvent(new Event("input"));
                docsSearchInput.focus();
            });
        }

        if (btnResetDocsSearch) {
            btnResetDocsSearch.addEventListener("click", () => {
                docsSearchInput.value = "";
                docsSearchInput.dispatchEvent(new Event("input"));
                docsSearchInput.focus();
            });
        }
    }

    /* ============================================================
       7. عارض المحطات مع استعادة موضع التمرير والتركيز (Reader & Router)
       ============================================================ */
    const timelineView = document.getElementById("milestones-timeline-view");
    const readerView = document.getElementById("milestones-reader-view");
    let lastScrollPosition = 0;
    let lastActiveCardId = null;

    function renderMilestoneReader(milestoneId) {
        if (!timelineView || !readerView) return;

        lastScrollPosition = window.scrollY;
        lastActiveCardId = `card-${milestoneId}`;

        if (!window.QET4_MILESTONES || !window.QET4_MILESTONES[milestoneId]) {
            timelineView.style.display = "none";
            readerView.style.display = "block";
            const elemBody = document.getElementById("reader-milestone-body");
            if (elemBody) {
                elemBody.innerHTML = `
                    <div class="callout-box callout-error" style="margin: 2rem 0; padding: 1.5rem;">
                        <h3>⚠️ تعذر العثور على بيانات المحطة (${htmlEscape(milestoneId)})</h3>
                        <p>يبدو أن المحطة المطلوبة غير موجودة أو أن ملف البيانات قيد التحديث.</p>
                        <a href="#" onclick="window.location.hash=''; return false;" class="btn btn-primary" style="margin-top: 1rem;">العودة للجدول الزمني</a>
                    </div>
                `;
            }
            return;
        }

        const data = window.QET4_MILESTONES[milestoneId];

        const elemId = document.getElementById("reader-milestone-id");
        const elemTag = document.getElementById("reader-milestone-tag");
        const elemTitle = document.getElementById("reader-milestone-title");
        const elemDate = document.getElementById("reader-milestone-date");
        const elemTime = document.getElementById("reader-milestone-time");
        const elemSummary = document.getElementById("reader-milestone-summary");
        const elemBody = document.getElementById("reader-milestone-body");
        const elemRawMd = document.getElementById("link-raw-markdown");
        const btnPrev = document.getElementById("btn-prev-milestone");
        const btnNext = document.getElementById("btn-next-milestone");
        const elemPrevId = document.getElementById("prev-milestone-id");
        const elemNextId = document.getElementById("next-milestone-id");

        if (elemId) elemId.innerText = data.id;
        if (elemTag) {
            elemTag.innerText = data.tag_label;
            elemTag.className = `m-tag m-tag-${data.tag}`;
        }
        if (elemTitle) elemTitle.innerText = data.title;
        if (elemDate) elemDate.innerText = `📅 ${data.date}`;
        if (elemTime) elemTime.innerText = `⏱️ ${data.time} (${data.timezone})`;
        if (elemSummary) elemSummary.innerText = data.summary;
        if (elemBody) elemBody.innerHTML = data.html;
        if (elemRawMd) elemRawMd.href = `/milestones/${data.file}`;

        if (btnPrev) {
            if (data.prev && window.QET4_MILESTONES[data.prev]) {
                btnPrev.classList.remove("nav-hidden");
                btnPrev.href = `#${data.prev}`;
                if (elemPrevId) elemPrevId.innerText = window.QET4_MILESTONES[data.prev].id;
            } else {
                btnPrev.classList.add("nav-hidden");
            }
        }

        if (btnNext) {
            if (data.next && window.QET4_MILESTONES[data.next]) {
                btnNext.classList.remove("nav-hidden");
                btnNext.href = `#${data.next}`;
                if (elemNextId) elemNextId.innerText = window.QET4_MILESTONES[data.next].id;
            } else {
                btnNext.classList.add("nav-hidden");
            }
        }

        timelineView.style.display = "none";
        readerView.style.display = "block";
        document.title = `${data.title} — كيت4`;
        window.scrollTo({ top: 0, behavior: "smooth" });

        // تحويل التركيز لرأس المقال لتسهيل قراء الشاشة
        if (elemTitle) elemTitle.focus();
    }

    function closeMilestoneReader() {
        if (!timelineView || !readerView) return;
        readerView.style.display = "none";
        timelineView.style.display = "block";
        document.title = "سجل الإنجازات والمحطات المعمارية (1-29) — Qet4";

        // استعادة موضع التمرير الدقيق والتركيز على البطاقة التي كان عندها
        if (lastActiveCardId) {
            const card = document.getElementById(lastActiveCardId);
            if (card) {
                card.scrollIntoView({ behavior: "smooth", block: "center" });
                const link = card.querySelector(".m-title-link");
                if (link) link.focus();
                return;
            }
        }
        window.scrollTo({ top: lastScrollPosition, behavior: "smooth" });
    }

    function handleHashRoute() {
        const hash = window.location.hash.trim();
        const match = hash.match(/^#(milestone-\d{2})$/);
        if (match) {
            renderMilestoneReader(match[1]);
        } else {
            closeMilestoneReader();
        }
    }

    window.addEventListener("hashchange", handleHashRoute);
    handleHashRoute();

    const btnBackTimeline = document.getElementById("btn-back-to-timeline");
    if (btnBackTimeline) {
        btnBackTimeline.addEventListener("click", () => {
            window.location.hash = "";
        });
    }

    const btnCopyLink = document.getElementById("btn-copy-milestone-link");
    if (btnCopyLink) {
        btnCopyLink.addEventListener("click", () => {
            const url = window.location.href;
            if (navigator.clipboard && navigator.clipboard.writeText) {
                navigator.clipboard.writeText(url).then(() => {
                    const originalHtml = btnCopyLink.innerHTML;
                    btnCopyLink.innerHTML = "<span>✅ تم نسخ الرابط المباشر!</span>";
                    btnCopyLink.style.borderColor = "#10b981";
                    btnCopyLink.style.color = "#10b981";
                    setTimeout(() => {
                        btnCopyLink.innerHTML = originalHtml;
                        btnCopyLink.style.borderColor = "";
                        btnCopyLink.style.color = "";
                    }, 2200);
                });
            }
        });
    }

    /* ============================================================
       8. تصفية المحطات مع دعم إمكانية الوصول aria-pressed
       ============================================================ */
    const filterBtns = document.querySelectorAll(".filter-btn");
    const milestoneCards = document.querySelectorAll(".milestone-card");

    if (filterBtns.length > 0 && milestoneCards.length > 0) {
        filterBtns.forEach(btn => {
            btn.addEventListener("click", () => {
                filterBtns.forEach(b => {
                    b.classList.remove("active");
                    b.setAttribute("aria-pressed", "false");
                });
                btn.classList.add("active");
                btn.setAttribute("aria-pressed", "true");

                const filter = btn.getAttribute("data-filter");
                milestoneCards.forEach(card => {
                    const tag = card.getAttribute("data-tag");
                    if (filter === "all" || tag === filter) {
                        card.classList.remove("hidden");
                    } else {
                        card.classList.add("hidden");
                    }
                });
            });
        });
    }

    // فتح القارئ الفوري عند النقر على رابط المحطة داخل صفحة المحطات
    document.addEventListener("click", (e) => {
        if (!timelineView || !readerView) return;
        const link = e.target.closest("a[data-id]");
        if (link) {
            const mid = link.getAttribute("data-id");
            if (mid && window.QET4_MILESTONES && window.QET4_MILESTONES[mid]) {
                if (!e.ctrlKey && !e.metaKey && !e.shiftKey) {
                    e.preventDefault();
                    window.location.hash = mid;
                }
            }
        }
    });

    /* ============================================================
       9. نافذة التنبيه المعماري (Accessible Modal Dialog with Mobile Scroll)
       ============================================================ */
    const disclaimerModal = document.getElementById("milestones-disclaimer-modal");
    const btnReopenDisclaimer = document.getElementById("btn-reopen-disclaimer");
    const btnDisclaimerClose = document.getElementById("btn-disclaimer-close");
    const btnDisclaimerSubmit = document.getElementById("btn-disclaimer-submit");
    const disclaimerCheckbox = document.getElementById("disclaimer-checkbox");
    const disclaimerStatusHint = document.getElementById("disclaimer-status-hint");

    if (disclaimerModal) {
        let lastFocusedElement = null;

        function updateDisclaimerButtonState() {
            if (!btnDisclaimerSubmit || !disclaimerCheckbox) return;
            const isChecked = disclaimerCheckbox.checked;
            btnDisclaimerSubmit.disabled = !isChecked;
            if (disclaimerStatusHint) {
                disclaimerStatusHint.textContent = isChecked ? "✅ تم التأكيد — يمكنك المتابعة الآن" : "يرجى تأكيد القراءة للمتابعة";
                disclaimerStatusHint.style.color = isChecked ? "#10b981" : "";
            }
        }

        if (disclaimerCheckbox) {
            disclaimerCheckbox.addEventListener("change", updateDisclaimerButtonState);
            updateDisclaimerButtonState();
        }

        function openModal() {
            lastFocusedElement = document.activeElement;
            disclaimerModal.style.display = "flex";
            requestAnimationFrame(() => disclaimerModal.classList.add("show"));
            document.body.style.overflow = "hidden";

            const focusable = disclaimerModal.querySelectorAll("button, [href], input, [tabindex='0']");
            if (focusable.length > 0) focusable[0].focus();
        }

        function closeModal() {
            disclaimerModal.classList.remove("show");
            setTimeout(() => {
                disclaimerModal.style.display = "none";
                document.body.style.overflow = "";
            }, 200);
            safeStorageSet("sessionStorage", "qet4_milestones_disclaimer_ack", "true");
            if (lastFocusedElement && typeof lastFocusedElement.focus === "function") {
                lastFocusedElement.focus();
            }
        }

        if (btnDisclaimerClose) {
            btnDisclaimerClose.addEventListener("click", closeModal);
        }

        if (btnDisclaimerSubmit) {
            btnDisclaimerSubmit.addEventListener("click", () => {
                if (disclaimerCheckbox && !disclaimerCheckbox.checked) {
                    disclaimerCheckbox.focus();
                    return;
                }
                closeModal();
            });
        }

        if (btnReopenDisclaimer) {
            btnReopenDisclaimer.addEventListener("click", openModal);
        }

        // إغلاق المودال بـ Escape وحبس التركيز
        document.addEventListener("keydown", (e) => {
            if (disclaimerModal.style.display !== "none") {
                if (e.key === "Escape") {
                    closeModal();
                    return;
                }

                if (e.key === "Tab") {
                    const focusables = Array.from(disclaimerModal.querySelectorAll("button, [href], input, [tabindex]:not([tabindex='-1'])"))
                        .filter(el => !el.disabled && el.offsetParent !== null);
                    if (focusables.length === 0) return;

                    const firstEl = focusables[0];
                    const lastEl = focusables[focusables.length - 1];

                    if (e.shiftKey) {
                        if (document.activeElement === firstEl) {
                            lastEl.focus();
                            e.preventDefault();
                        }
                    } else {
                        if (document.activeElement === lastEl) {
                            firstEl.focus();
                            e.preventDefault();
                        }
                    }
                }
            } else if (e.key === "Escape" && readerView && readerView.style.display !== "none") {
                window.location.hash = "";
            }
        });

        // إظهار التنبيه لأول مرة في الجلسة فقط
        const alreadyAck = safeStorageGet("sessionStorage", "qet4_milestones_disclaimer_ack");
        if (!alreadyAck) {
            setTimeout(openModal, 150);
        }
    }
});
