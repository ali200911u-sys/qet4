#!/usr/bin/env bash
# run_proofs_parallel.sh — يشغّل إثباتات Kani بالتوازي مع حد 2GB على كل process
set -uo pipefail

PROOFS_DIR="$(cd "$(dirname "$0")" && pwd)"
KANI="$HOME/.cargo/bin/cargo"
JOBS=2                            # 2 بالتوازي (5GB متاحة)
MEM_GB=2                          # 2GB لكل process
MEM_KB=$((MEM_GB * 1024 * 1024))
RESULTS="$PROOFS_DIR/.kani_results"
mkdir -p "$RESULTS"

GREEN='\033[0;32m'; RED='\033[0;31m'; YELLOW='\033[1;33m'; NC='\033[0m'; BOLD='\033[1m'

# ── اكتشاف الـ harnesses تلقائياً من ملفات src/*.rs ────────────────────────
# أي دالة #[kani::proof] تبدأ بـ verify_ أو contract_ تُدرج تلقائياً
mapfile -t HARNESSES < <(
    grep -hE '^(pub\s+)?fn (verify_|contract_)[a-zA-Z0-9_]+\(' "$PROOFS_DIR"/src/*.rs \
    | sed 's/.*fn \([a-zA-Z0-9_]*\)(.*/\1/' \
    | sort -u
)

TOTAL=${#HARNESSES[@]}
echo -e "${BOLD}🔬 تشغيل $TOTAL harness (اكتُشفت تلقائياً، ${JOBS} بالتوازي، حد ${MEM_GB}GB/process)...${NC}"
echo -e "${YELLOW}━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━${NC}"

# ── تشغيل كل harness كـ background job مع ulimit ─────────────────────────────
PIDS=()
NAMES_RUNNING=()

wait_slot() {
    # انتظر حتى يتحرر slot (عدد الـ jobs < JOBS)
    while [[ ${#PIDS[@]} -ge $JOBS ]]; do
        local new_pids=()
        local new_names=()
        for i in "${!PIDS[@]}"; do
            if kill -0 "${PIDS[$i]}" 2>/dev/null; then
                new_pids+=("${PIDS[$i]}")
                new_names+=("${NAMES_RUNNING[$i]}")
            fi
        done
        PIDS=("${new_pids[@]+"${new_pids[@]}"}")
        NAMES_RUNNING=("${new_names[@]+"${new_names[@]}"}")
        if [[ ${#PIDS[@]} -ge $JOBS ]]; then
            sleep 1
        fi
    done
}

for name in "${HARNESSES[@]}"; do
    # تجاهل إذا اجتازت سابقاً
    if [[ -f "$RESULTS/${name}.status" ]] && [[ "$(cat "$RESULTS/${name}.status" 2>/dev/null)" == "PASS" ]]; then
        echo -e "  ${GREEN}⏭ SKIP${NC}  $name"
        continue
    fi

    wait_slot

    # شغّل في subshell مع ulimit
    (
        ulimit -v "$MEM_KB" 2>/dev/null || true
        log="$RESULTS/${name}.log"
        if cd "$PROOFS_DIR" && $KANI kani \
                --harness "$name" \
                -Z unstable-options \
                --ignore-global-asm \
                > "$log" 2>&1; then
            echo "PASS" > "$RESULTS/${name}.status"
            echo -e "  ${GREEN}✅ PASS${NC}  $name"
        else
            if grep -q "VERIFICATION:- SUCCESSFUL" "$log" 2>/dev/null; then
                echo "PASS" > "$RESULTS/${name}.status"
                echo -e "  ${GREEN}✅ PASS${NC}  $name"
            elif grep -q "VERIFICATION:- FAILED" "$log" 2>/dev/null; then
                echo "FAIL" > "$RESULTS/${name}.status"
                echo -e "  ${RED}❌ FAIL${NC}  $name"
            else
                echo "ERR" > "$RESULTS/${name}.status"
                echo -e "  ${RED}💥 ERR ${NC}  $name"
            fi
        fi
    ) &

    PIDS+=($!)
    NAMES_RUNNING+=("$name")
done

# انتظر كل الـ jobs المتبقية
wait

# ── ملخص النتائج ──────────────────────────────────────────────────────────────
echo -e "\n${YELLOW}━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━${NC}"
echo -e "${BOLD}📊 النتائج النهائية:${NC}\n"

PASS=0; FAIL=0; ERR=0
for name in "${HARNESSES[@]}"; do
    sf="$RESULTS/${name}.status"
    [[ -f "$sf" ]] || { echo -e "  ${RED}❓${NC} $name (لم تُشغَّل)"; ((ERR++)); continue; }
    s=$(cat "$sf")
    case "$s" in
        PASS) echo -e "  ${GREEN}✅${NC} $name"; ((PASS++)) ;;
        FAIL) echo -e "  ${RED}❌${NC} $name"; ((FAIL++))
              tail -5 "$RESULTS/${name}.log" | sed 's/^/     /' ;;
        ERR)  echo -e "  ${RED}💥${NC} $name"
              grep "error\[E" "$RESULTS/${name}.log" 2>/dev/null | head -2 | sed 's/^/     /' || true
              ((ERR++)) ;;
    esac
done

echo -e "\n${YELLOW}━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━━${NC}"
echo -e "${BOLD}  ${GREEN}${PASS} ✅ نجح${NC}  |  ${RED}${FAIL} ❌ فشل${NC}  |  ${RED}${ERR} 💥 خطأ${NC}"

[[ $FAIL -eq 0 && $ERR -eq 0 ]] && \
    echo -e "${GREEN}${BOLD}🎉 كل الإثباتات نجحت!${NC}" && exit 0 || \
    echo -e "${RED}${BOLD}⚠️  logs في: $RESULTS${NC}" && exit 1
