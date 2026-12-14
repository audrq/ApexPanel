# Faz 5: Son rötuş ve ölçüm Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** ApexPanel'i günlük kullanıma hazır bir sürüm paketi hâline getirmek: exe 10 MB sınırından uzaklaşsın, Windows açılışında başlasın, kurulumsuz zip'ten tek adımda kurulsun, ölçümler yazılsın.

**Architecture:** Yeni crate ya da yeni bağımlılık yok. Boyut yalnızca derleme profili ve özellik bayraklarıyla düşürülür; açılışta başlatma mevcut HKCU Run yolunu (`autostart.rs`) kullanır; paket `tools/paket/` altındaki PowerShell betikleriyle `dist/` içine üretilir.

**Tech Stack:** Rust, Slint 1.19, windows-sys, Windows PowerShell 5.1.

**Spec:** `docs/superpowers/specs/2026-12-13-apexpanel-design.md`; `docs/ROADMAP.md`.

## Global Constraints
- Arka plan boşta ≤ 2 MB özel çalışma kümesi, pencere ≤ 50 MB, exe ≤ 10 MB, ağ trafiği yok.
- Davranış değişmez: boyut küçültme uğruna özellik kaldırılmaz (resim biçimleri PNG/JPEG/GIF, koyu/açık tema, Türkçe karakterler, erişilebilir pencere).
- Kullanıcıya görünen her metin Türkçe.
- Cihaza yeni yazma yolu eklenmez.

## Review Focus
1. Açılışta başlatma kapatılınca Run kaydı, başka yoldaki eski bir exe'yi gösterse de silinir.
2. `kur.ps1` var olan `config.toml` içindeki diğer ayarları bozmaz (BOM yazmaz, yalnızca `autostart` satırını değiştirir).
3. `kaldir.ps1` yalnızca kendi kurulum klasörünü siler; `%APPDATA%\ApexPanel` (ayarlar, yedek) kalır.
4. Boyut için yapılan derleme ayarı çalışma davranışını değiştirmez (`panic = "abort"` korunur, testler geçer).

---

### Task 1: Exe boyutunu küçült
**Eleman:** kidemli-muhendis.
**Files:** Modify `Cargo.toml`, `crates/*/Cargo.toml`, gerekirse `crates/apexpanel/build.rs`.

- [ ] Temel ölçüm: `cargo build --release -p apexpanel`, exe baytı.
- [ ] Linker map (`RUSTFLAGS="-C link-arg=/MAP:..."`) ya da eşdeğeriyle en büyük parçaları bul.
- [ ] Adayları tek tek dene, her birinin boyut farkını tabloya yaz: opt-level `z`/`s`, Slint özellik bayrakları, gömülü kaynak ayarları, linker seçenekleri, kullanılmayan bağımlılık/özellik.
- [ ] İşe yarayanları uygula; `cargo test` ve `cargo clippy --all-targets` geçer. Commit: `build: exe boyutunu küçült`.

### Task 2: Açılışta başlatma
**Eleman:** ana oturum (küçük düzeltme).
**Files:** Modify `crates/apexpanel/src/autostart.rs`.

Başlatma zaten var (`autostart::set`, ayar sayfası ve tepsi menüsü). Eksik: kapatırken kayıt başka bir exe yolunu gösteriyorsa silinmiyor.

- [ ] Kapatma yolunda eşleşmeye değil değerin varlığına bak; `real_registry_roundtrip` testine eski yol durumunu ekle. Commit: `fix(autostart): eski yola ait Run kaydı da silinsin`.

### Task 3: Sürüm paketi
**Eleman:** opencode (K3), ana oturum inceler.
**Files:** Create `tools/paket/{paketle.ps1,kur.ps1,kur.cmd,kaldir.ps1,kaldir.cmd,KULLANIM.md}`; Modify `.gitignore` (`dist/`).

- [ ] `paketle.ps1`: release derler, `dist/ApexPanel-<sürüm>.zip` üretir (exe + betikler + KULLANIM.md).
- [ ] `kur.ps1`: çalışan ApexPanel'i kapatır, exe'yi `%LOCALAPPDATA%\Programs\ApexPanel` içine kopyalar, `config.toml`'da `autostart = true` yapar, Başlat menüsü kısayolu oluşturur, programı başlatır.
- [ ] `kaldir.ps1`: programı kapatır, Run kaydını, kısayolu ve kurulum klasörünü siler; ayarlar ve yedek kalır.
- [ ] Commit: `feat(paket): kurulum betikleri ve kullanım notu`.

### Faz sonu
- [ ] Ölçüm: boşta özel çalışma kümesi, 60 sn CPU süresi, pencere belleği, exe boyutu → ROADMAP.
- [ ] `bas-muhendis` (effort high) tüm dal incelemesi; bulgular düzeltilir.
- [ ] ROADMAP güncellenir, `master`'a hızlı ileri birleştirilir, dal silinir.
