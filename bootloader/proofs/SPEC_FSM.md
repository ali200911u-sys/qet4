# SPEC_FSM — المواصفة الرسمية لآلة حالات البوتلودر

> **الغرض:** توثيق رياضي لحالات تنفيذ البوتلودر وانتقالاتها وإثبات الحتمية.

---

## 1. تعريف آلة الحالات (FSM Definition)

```
M = (S, Σ, δ, S₀, Sfinal, F_err)
```

| الرمز | المعنى |
|-------|--------|
| `S` | مجموعة الحالات |
| `Σ` | مجموعة الأحداث (نجاح / فشل كل عملية) |
| `δ` | دالة الانتقال: δ: S × Σ → S |
| `S₀` | الحالة الابتدائية |
| `Sfinal` | الحالة النهائية (القفز للكرنل) |
| `F_err` | مجموعة حالات الخطأ (halt) |

---

## 2. مجموعة الحالات S

```
S = {
  S₀        — دخول efi_main: SystemTable صالح، المقاطعات قد تكون مفعّلة
  S_GOP     — بعد تهيئة GOP Framebuffer
  S_RSDP    — بعد العثور على ACPI RSDP
  S_ELF     — بعد تحميل kernel ELF @ 0x100000
  S_MMAP    — بعد GetMemoryMap (UEFI لا يزال يعمل)
  S_EXIT    — بعد ExitBootServices (نقطة اللاعودة)
  S_CLI     — بعد CLI (المقاطعات معطّلة تماماً)
  S_BOOT    — بعد fill_boot_info (BootInfo مكتملة)
  Sfinal    — لحظة JMP kernel_main_uefi
  S_ERR     — حالة خطأ فادح (halt)
}
```

---

## 3. دالة الانتقال δ

```
δ(S₀,    GOP_OK)    = S_GOP
δ(S₀,    GOP_FAIL)  = S_ERR   ⚠️  لا framebuffer = لا إقلاع

δ(S_GOP,  RSDP_OK)  = S_RSDP
δ(S_GOP,  RSDP_FAIL)= S_RSDP  ✓  RSDP اختياري (ACPI قد لا يكون مطلوباً)

δ(S_RSDP, ELF_OK)   = S_ELF
δ(S_RSDP, ELF_FAIL) = S_ERR   ⚠️  لا كرنل = لا إقلاع

δ(S_ELF,  MMAP_OK)  = S_MMAP
δ(S_ELF,  MMAP_FAIL)= S_ERR

δ(S_MMAP, EXIT_OK)  = S_EXIT  ⛔  نقطة اللاعودة — لا يمكن العودة لـ UEFI
δ(S_MMAP, EXIT_FAIL)= S_ERR

δ(S_EXIT, CLI)      = S_CLI   ← cli فوري بعد ExitBootServices
δ(S_CLI,  BOOT_OK)  = S_BOOT
δ(S_BOOT, JUMP)     = Sfinal
}
```

---

## 4. الخصائص الحتمية (Determinism Properties)

### P1 — حتمية الانتقال
```
∀ s ∈ S, ∀ e ∈ Σ: |δ(s, e)| = 1
```
لكل حالة وحدث، يوجد مسار انتقال واحد فقط — لا غموض.

### P2 — استحالة الوصول لـ Sfinal قبل S_EXIT
```
∀ مسار p: (Sfinal ∈ p) → (S_EXIT ∈ p) ∧ (S_EXIT يسبق Sfinal في p)
```
لا يمكن القفز للكرنل قبل الخروج من UEFI Boot Services.

### P3 — استحالة ExitBootServices قبل اكتمال البيانات
```
∀ مسار p: (S_EXIT ∈ p) → (S_ELF ∈ p) ∧ (S_MMAP ∈ p)
```
لا يمكن الخروج من UEFI قبل تحميل الكرنل وجمع خريطة الذاكرة.

### P4 — المقاطعات معطّلة لحظة القفز
```
∀ مسار p: (Sfinal ∈ p) → (S_CLI ∈ p) ∧ RFLAGS.IF = 0
```

---

## 5. إثبات انتهاء الحلقات (Termination)

### حلقة load_kernel (ELF segments)
```
V(i) = phdr_count - i       // دالة تناقصية
∀ iteration: V(i+1) = V(i) - 1 < V(i)
V(phdr_count) = 0           // شرط الإيقاف
```
**الإثبات:** `phdr_count` ثابت ≤ 64 (ELF header قرأه مسبقاً). `i` يتزايد بمقدار 1 كل دورة. إذن: `V(i) → 0` في خطوات منتهية.

### حلقة fill_boot_info (EFI descriptors)
```
V(j) = descriptor_count - j
descriptor_count = mmap_size / descriptor_size ≤ 256  (مثبَّت بالحجم الأقصى للـ Buffer)
```
**الإثبات:** `descriptor_size ≥ 48` (حد EFI الأدنى). إذن `descriptor_count ≤ 64KB/48 ≈ 1365` — منتهٍ.

---

## 6. مسار التنفيذ الصحيح الوحيد

```
S₀ → S_GOP → S_RSDP → S_ELF → S_MMAP → S_EXIT → S_CLI → S_BOOT → Sfinal
```

أي انحراف عن هذا المسار يُفضي إلى `S_ERR` (halt: `cli; hlt`).

