#!/usr/bin/env bash
# website/deploy.sh — سكربت البناء والرفع المباشر لموقع كيت4 إلى Cloudflare Pages
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "$SCRIPT_DIR/.." && pwd)"

# ألوان المخرجات
CYAN='\033[0;36m'
GREEN='\033[0;32m'
YELLOW='\033[1;33m'
RED='\033[0;31m'
NC='\033[0m' # No Color

echo -e "${CYAN}====================================================${NC}"
echo -e "${CYAN}🚀 سكربت الرفع المباشر لنواة كيت4 إلى Cloudflare Pages${NC}"
echo -e "${CYAN}====================================================${NC}"

# 1. تحميل متغيرات البيئة إن وجدت (.env أو website/.env)
if [ -f "$ROOT_DIR/.env" ]; then
    echo -e "${GREEN}🔍 تم العثور على ملف $ROOT_DIR/.env${NC}"
    # shellcheck disable=SC1091
    set -a; source "$ROOT_DIR/.env"; set +a
elif [ -f "$SCRIPT_DIR/.env" ]; then
    echo -e "${GREEN}🔍 تم العثور على ملف $SCRIPT_DIR/.env${NC}"
    # shellcheck disable=SC1091
    set -a; source "$SCRIPT_DIR/.env"; set +a
fi

# اسم المشروع في كلاود فلير (افتراضياً: qet4)
PROJECT_NAME="${CLOUDFLARE_PROJECT_NAME:-qet4}"
SKIP_BUILD=false

# معالجة المعاملات
while [[ $# -gt 0 ]]; do
    case "$1" in
        -p|--project)
            PROJECT_NAME="$2"
            shift 2
            ;;
        --skip-build)
            SKIP_BUILD=true
            shift
            ;;
        -h|--help)
            echo "الاستخدام: ./website/deploy.sh [خيارات]"
            echo ""
            echo "الخيارات:"
            echo "  -p, --project <NAME>   اسم مشروع Cloudflare Pages (افتراضياً: qet4)"
            echo "  --skip-build           تخطي خطوة البناء وإعادة التحقق"
            echo "  -h, --help             عرض تعليمات الاستخدام"
            echo ""
            echo "المتغيرات البيئية المدعومة:"
            echo "  CLOUDFLARE_API_TOKEN   رمز الـ API للرفع التلقائي بدون واجهة"
            echo "  CLOUDFLARE_ACCOUNT_ID  معرف الحساب (اختياري عند وجود توكن)"
            echo "  CLOUDFLARE_PROJECT_NAME اسم المشروع في كلاود فلير"
            exit 0
            ;;
        *)
            echo -e "${RED}❌ خيار غير معروف: $1${NC}"
            exit 1
            ;;
    esac
done

# 2. بناء الموقع والتحقق المعماري الصارم
if [ "$SKIP_BUILD" = false ]; then
    echo -e "\n${YELLOW}⚙️  [1/3] جاري بناء وتجميع الموقع وفحصه معمارياً...${NC}"
    python3 "$SCRIPT_DIR/build.py"
    bash "$SCRIPT_DIR/pack.sh"
else
    echo -e "\n${YELLOW}⏩ تم تخطي خطوة البناء بطلب المستخدم.${NC}"
fi

# 3. التحقق من جاهزية npx و wrangler
if ! command -v npx > /dev/null 2>&1; then
    echo -e "${RED}❌ لم يتم العثور على npx! يرجى تثبيت Node.js للمتابعة.${NC}"
    exit 1
fi

echo -e "\n${YELLOW}🔐 [2/3] التحقق من صلاحيات الدخول في Cloudflare...${NC}"
if [ -n "${CLOUDFLARE_API_TOKEN:-}" ]; then
    echo -e "${GREEN}✓ تم العثور على CLOUDFLARE_API_TOKEN (وضع التوثيق عبر الـ Token)${NC}"
else
    # فحص ما إذا كان المستخدم مسجلاً بالفعل
    if ! npx wrangler whoami > /dev/null 2>&1; then
        echo -e "${YELLOW}⚠️ لم يتم تسجيل الدخول مسبقاً في Wrangler.${NC}"
        echo -e "${CYAN}🌐 سيتم فتح المتصفح لتسجيل الدخول السريع في كلاود فلير بنقرة واحدة...${NC}"
        npx wrangler login
    else
        echo -e "${GREEN}✓ جلسة الدخول في Wrangler نشطة وموثقة.${NC}"
    fi
fi

# 4. الرفع المباشر إلى Cloudflare Pages
echo -e "\n${YELLOW}📤 [3/3] جاري رفع مخرجات الإنتاج إلى Cloudflare Pages (المشروع: ${PROJECT_NAME})...${NC}"
npx wrangler pages deploy "$SCRIPT_DIR/dist" \
    --project-name="$PROJECT_NAME" \
    --commit-dirty=true

echo -e "\n${GREEN}====================================================${NC}"
echo -e "${GREEN}🎉 تم رفع وتحديث الموقع بنجاح على Cloudflare Pages!${NC}"
echo -e "${GREEN}🌐 الدومين الرسمي: https://qet4.com${NC}"
echo -e "${GREEN}====================================================${NC}"
