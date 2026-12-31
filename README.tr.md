<div align="center">

<img src="assets/velt-icon.svg" alt="Velt simgesi" width="104" height="104">

# Velt MacOS Port

**Orijinal Velt görev yöneticisi, artık macOS üzerinde tamamen native çalışıyor — Rust diliyle, birebir aynı Rust ile çizilen arayüz, temalar ve Velt+ özellikleriyle.**

[English](README.md) | **Türkçe** | [简体中文](README.zh-CN.md)

[![Platform](https://img.shields.io/badge/macOS-13%2B%20(Apple%20Silicon%20%26%20Intel)-000000?style=flat-square&logo=apple)](https://github.com/satriyaa67/Velt-MacOS-port/releases/latest)
[![Rust](https://img.shields.io/badge/Rust-2024%20Edition-DEA584?style=flat-square&logo=rust&logoColor=white)](https://www.rust-lang.org/)
[![UI](https://img.shields.io/badge/UI-Orijinal%20CoreGraphics%20%2B%20CoreText-007AFF?style=flat-square)](#arayüz-11-nasıl-korundu)
[![License](https://img.shields.io/badge/Lisans-MIT-16A34A?style=flat-square)](LICENSE)
[![Upstream](https://img.shields.io/badge/Orijinal-XingLingQAQ%2FVelt%20v0.4.1-blueviolet?style=flat-square)](https://github.com/XingLingQAQ/Velt)

[**macOS için İndir (.dmg)**](https://github.com/satriyaa67/Velt-MacOS-port/releases/latest) · [Ekran Görüntüleri](#ekran-görüntüleri) · [Native Mimari](#native-macos-mimarisi) · [Kaynaktan Derleme](#kaynaktan-derleme) · [Credits / Orijinal Proje](#credits-orijinal-proje-ve-teşekkür)

<img src="docs/showcase/macos/processes-paper-light.png" alt="Velt MacOS Port — canlı Mac verileriyle Süreçler sayfası" width="100%">

</div>

---

## Genel Bakış

**Velt MacOS Port**, başlangıçta Windows için Direct2D ile çizilen saf Rust görev yöneticisi **[Velt](https://github.com/XingLingQAQ/Velt)** (`v0.4.1`) sürümünün **macOS'a tamamen native Rust ile taşınmış** halidir.

Bu proje **Electron değildir**, **WebView sarmalayıcısı değildir** ve **arayüzü yeniden tasarlanmamıştır**. Orijinal Velt önyüzü (`crates/velt-ui`) — her sayfa, kart, tablo, üç tema, animasyon eğrisi, tıklama alanı, klavye kısayolu ve ikon — **değiştirilmeden** derlenir. Yalnızca altındaki Windows sistem katmanı native macOS API'leriyle yeniden yazılmıştır.

| Katman | macOS üzerindeki karşılığı |
| :--- | :--- |
| **Dil** | %100 Rust (edition 2024), aynı Cargo çalışma alanı |
| **Arayüz çizimi** | Orijinal `painter.rs` komutları **CoreGraphics**, **CoreText** ve **ImageIO** ile çalıştırılır, AppKit `CALayer` üzerinde gösterilir |
| **Pencere & kabuk** | Native **AppKit** çerçevesiz `NSWindow`, özel `NSView`, canlı verili `NSStatusItem` menü çubuğu simgesi, native menüler ve diyaloglar |
| **Sistem telemetrisi** | **Mach** (`host_processor_info`, `host_statistics64`), **libproc**, **IOKit** (`IOAccelerator`, disk istatistikleri), Apple Silicon **IOHID** sıcaklık sensörleri, Metal ve SystemConfiguration |
| **Servisler & başlangıç** | **launchd** (`LaunchDaemon` / `LaunchAgent` + `launchctl`) |
| **İmza doğrulaması** | **Security.framework** `SecStaticCode` (Authenticode yerine) |

WebView yok, .NET yok, harici çalışma zamanı yok — doğrudan native macOS uygulaması (`Velt.app`).

---

## İndirme & Kurulum

Hazır derlenmiş Apple Silicon paketlerini **[Releases (Sürümler) sayfasından](https://github.com/satriyaa67/Velt-MacOS-port/releases/latest)** indirebilirsiniz:

| Sürüm | İçerik | Doğrudan İndirme |
| :--- | :--- | :--- |
| **Velt+ (Önerilen)** | Üç tema (**Velt Paper**, **Fluent**, **Neutral**) + canlı tema değiştirici + tüm **Velt+** özellikleri (Kernel denetimi, kurallar, webhook, ayrıcalıklı servis) | **[Velt-0.4.1-plus-macos.dmg](https://github.com/satriyaa67/Velt-MacOS-port/releases/download/v0.4.1-macos.1/Velt-0.4.1-plus-macos.dmg)** |
| **Standart (Velt Paper)** | Sade beyaz/koyu + Cobalt Blue Velt Paper teması, en küçük boyut | **[Velt-0.4.1-standard-macos.dmg](https://github.com/satriyaa67/Velt-MacOS-port/releases/download/v0.4.1-macos.1/Velt-0.4.1-standard-macos.dmg)** |

> **Mimari notu**: Hazır `.dmg` dosyaları **Apple Silicon (arm64)** içindir. Intel Mac kullanıcıları aşağıdaki tek komutla kaynaktan derleyebilir (`./scripts/build-macos.sh`).

### Kurulum adımları

1. `.dmg` dosyasını indirin ve açın.
2. İçindeki **`Velt.app`** uygulamasını **`Applications` (Uygulamalar)** klasörü simgesinin üzerine sürükleyin.
3. Velt'i Launchpad, Spotlight veya Uygulamalar klasöründen açın (`open /Applications/Velt.app`).

> **Gatekeeper / yerel imza notu**: Paketler ücretli Apple Developer sertifikası yerine yerel çalışma için **ad-hoc imzalıdır**. İlk açılışta macOS uyarı verirse `Velt.app` üzerine **sağ tıklayıp bir kez Open (Aç)** seçin veya şu komutu çalıştırın:
> ```bash
> xattr -cr /Applications/Velt.app
> ```

### İsteğe bağlı macOS izinleri

| İzin / Yetki | Neden gerekir? | Zorunlu mu? |
| :--- | :--- | :--- |
| **Gerekmez** | Süreç listesi, CPU/RAM/GPU/disk/ağ verileri, sıcaklıklar, portlar, servisler, başlangıç öğeleri, tepsi simgesi, yüzen hap (pill), global kısayollar (`Carbon RegisterEventHotKey`) | **Temel izleme kutudan çıktığı gibi çalışır** |
| **Erişilebilirlik (Accessibility)** | Diğer uygulamaların pencerelerini bulma/taşıtma/etkinleştirme (Window Spy vb.) | Sadece başka uygulamaların pencerelerini kontrol için |
| **Ekran Kaydı** | Bazı uygulamaların pencere başlıklarını Quartz üzerinden okumak | İsteğe bağlı |
| **Yönetici / Root** | Velt+ ayrıcalıklı yardımcısını kurma (`launchd` daemon `com.velt.service`), tam önbellek temizliği (`/usr/sbin/purge`), GPU Watt ölçümü (`powermetrics`) | Sadece ayrıcalıklı Velt+ işlemleri için |

---

## macOS'ta Çalışan Özellikler

- **Süreçler**: Gerçek canlı süreç listesi (`libproc` + Mach), native `.app` ikonları, Uygulama/Arka plan/Sistem gruplaması, CPU, bellek (`ri_phys_footprint`), disk G/Ç, süreç bazlı ağ hızı (`nettop -L 0` CSV akışı), komut satırı ve ortam değişkenleri (`KERN_PROCARGS2`), çalışma dizini, süreç ağacı, thread listesi ve duraklat/devam ettir, öncelik (`renice`), kod imzası rozetleri ve çalışma süresi.
- **Performans**: Genel ve çekirdek bazlı CPU eğrileri, Etkinlik Monitörü tipi bellek dağılımı ve basıncı, disk G/Ç hızları (`IOBlockStorageDriver`), ağ arayüzü hızları (`getifaddrs` + SystemConfiguration), Metal/IOKit GPU kullanımı (`Device Utilization %`, `Renderer Utilization %`, bellek), Apple Silicon GPU sıcaklığı ve 30 güne kadar ısı haritaları.
- **Başlangıç & Servisler**: Native **LaunchAgents / LaunchDaemons** yönetimi (etkinleştir, kapat, Çöp Kutusu'na taşı, yeni öğe ekle) ve **launchd servisleri** sayfası (`launchctl` ile başlat/durdur/yeniden başlat).
- **Bellek Temizleyici**: Gerçek macOS bellek istatistikleri ve temizlik hedefleri (`malloc_zone_pressure_relief`, `sync`, yetkili `/usr/sbin/purge`).
- **Dosya Kilitleri & Portlar**: Native `libproc` soket tanıtıcılarıyla TCP/UDP dinleme portları, dosya yolunu açık tutan süreçler (vnode tanıtıcıları) ve DNS önbelleği temizleme (`dscacheutil`).
- **Masaüstü Bileşenleri & Tepsi**: Yüzen telemetri kapsülü (floating pill), menü çubuğunda canlı CPU/bellek ikonu ve değerleri, native açılır menüler.
- **Kısayollar & Görev Yöneticisi Kısayolu**: Carbon API ile global kısayollar (Erişilebilirlik izni gerektirmez), `Ctrl+Shift+Esc` yakalama, `Cmd`/`Ctrl` kısayol desteği ve native IME metin girişi (`NSTextInputClient`).
- **Velt+**:
  - Üç tema arasında perde animasyonuyla anında geçiş.
  - **Kernel sayfası**: `kmutil` ile yüklü çekirdek uzantıları (isteğe bağlı `SecStaticCode` imza doğrulaması), `zprint` ile gerçek **XNU çekirdek zone belleği** ve artış trendleri, watchdog'lu süreç/çekirdek aktivite tanılaması.
  - **Koruma & yetki inceleme**: macOS imza/SIP durumu (`csops`), süreç entitlement listesi, açık dosya tanıtıcıları.
  - **Uyarılar & Webhook**: Boşta kalma süresi algılama (`CGEventSource`), işlem kapanma/CPU/bellek/sıcaklık kuralları, 8 webhook hazır ayarı (`NSURLSession` ile gönderim), AES-256-CBC + HMAC-SHA256 gizli anahtar koruması, tetik sonrası güç aksiyonları (kilitle, uykuya geçir, kapat).
  - **Ayrıcalıklı servis**: `VeltService` aynı binary içinde yer alır, `launchd` daemon'u (`com.velt.service`) olarak kurulur ve aynı ikili protokolle **Unix domain socket** üzerinden haberleşir.

---

## Ekran Görüntüleri

Aşağıdaki görsellerin tamamı macOS üzerinde **gerçek Velt önyüzü** tarafından üretilmiştir: ya canlı çalışan pencerenin kendi yüzeyinden alınmıştır ya da bu Mac'ten (Apple Silicon `Apple A18 Pro`) toplanan gerçek `SystemCollector` telemetrisiyle çizilmiştir.

### Üç orijinal tema macOS'ta

| Velt Paper (Açık) | Fluent | Neutral |
| :---: | :---: | :---: |
| <img src="docs/showcase/macos/processes-paper-light.png" alt="Velt Paper teması" width="360"> | <img src="docs/showcase/macos/processes-fluent-light.png" alt="Fluent teması" width="360"> | <img src="docs/showcase/macos/processes-neutral-light.png" alt="Neutral teması" width="360"> |

### Apple Silicon Performansı & Koyu Mod

| Performans (Apple A18 Pro, canlı çekirdekler) | Koyu Mod Süreçler |
| :---: | :---: |
| <img src="docs/showcase/macos/performance-paper-light.png" alt="Performans sayfası" width="480"> | <img src="docs/showcase/macos/processes-paper-dark.png" alt="Koyu mod süreçler" width="480"> |

### Velt+ Çekirdek Denetimi (gerçek `kmutil` ve `zprint` verileri)

| Sürücüler (yüklü kext'ler) | Çekirdek Belleği (XNU zone'ları ve trendleri) |
| :---: | :---: |
| <img src="docs/showcase/macos/plus-drivers.png" alt="Yüklü çekirdek uzantıları" width="480"> | <img src="docs/showcase/macos/plus-pools.png" alt="XNU kernel zone belleği" width="480"> |

### Gerçek macOS penceresi & Mac OS etiketleri

| Canlı macOS `NSWindow` yüzeyi ve ilk kurulum sihirbazı | `Mac OS` entegrasyon etiketleriyle Ayarlar |
| :---: | :---: |
| <img src="docs/showcase/macos/live-window-onboarding.png" alt="Canlı Velt macOS penceresi" width="480"> | <img src="docs/showcase/macos/settings-system-mac-os.png" alt="Mac OS entegrasyon ayarları" width="480"> |

---

## Native macOS Mimarisi

### Arayüz 1:1 nasıl korundu?

Velt hiçbir zaman WebView kullanmadı; arayüzü Rust ile Direct2D/DirectWrite çizim komutları (`painter.rs`) ve `taffy` yerleşim motoruyla özel olarak çiziliyor.

Yaklaşık 89.000 satırlık arayüz kodunu SwiftUI'a yeniden yazmak yerine, bu port `platform/macos/shims/` altında Velt'in kullandığı `windows` tiplerini birebir sunan küçük Rust uyumluluk paketleri sağlar ve çizim komutlarını **CoreGraphics + CoreText + ImageIO** üzerinde çalıştırır. Sonuç olarak `painter.rs` ve tema/sayfa dosyaları **orijinaliyle birebir aynı kalır**.

### Sistem eşlemesi özeti

| Windows orijinali | macOS native karşılığı |
| :--- | :--- |
| Direct2D / DirectWrite | CoreGraphics, CoreText, ImageIO → `CALayer.contents` |
| Win32 `HWND` / mesaj döngüsü / `NotifyIcon` | AppKit `NSWindow`, `NSView`, `NSStatusItem` |
| Win32 süreç/iş parçacığı API'leri | Mach, `libproc`, `sysctl` |
| SCM Windows Servisleri | `launchd` + `launchctl` |
| Kayıt defteri `Run` / Görev Zamanlayıcı | `LaunchAgent` / `LaunchDaemon` |
| Authenticode | Security.framework `SecStaticCode` |
| DPAPI | Kullanıcıya özel `0600` anahtar dosyası + AES-256-CBC / HMAC-SHA256 |
| Named Pipe (Velt+ IPC) | Unix domain socket (`/var/run/velt-plus-admin.sock`, salt-okunur uç ile aynı ikili protokol) |
| `velt-setup` `.exe` kurulum paketi | `Velt.app` + `.dmg` imajı (`scripts/build-macos.sh`) |

### Dürüst macOS sınırları (uydurma veri yok)

macOS/XNU üzerinde karşılığı olmayan Windows NT iç yapıları (DPC/ISR sürücü gecikmeleri, registry sayaçları, PPL/TrustedInstaller belirteçleri, PawnIO/ADL2/IGCL, başka sürecin tanıtıcısını zorla kapatma) uydurulmaz: ilgili yerlerde `0`/boş değer, `Unknown` veya gerçek `AccessDenied` döner. Arayüzde ve kurulumda `"Windows"` kelimesi içeren etiketler `"Mac OS"` olarak güncellenmiştir. Yazı tipi olarak macOS'ta Segoe UI yerine native SF Pro kullanılır.

---

## Kaynaktan Derleme

### Gereksinimler

- macOS 13 veya üzeri (macOS 27, Apple Silicon `arm64` üzerinde test edildi)
- Rust stable araç zinciri (edition 2024)
- Xcode Command Line Tools (`xcode-select --install`) — tam Xcode gerekmez

### Tek komutla derleme ve paketleme

```bash
git clone https://github.com/satriyaa67/Velt-MacOS-port.git
cd Velt-MacOS-port

# Velt+ (3 tema + Plus) derle ve DMG üret -> dist/macos/plus/
./scripts/build-macos.sh --edition plus --dmg

# Standart Velt Paper sürümünü derle ve DMG üret -> dist/macos/standard/
./scripts/build-macos.sh --edition standard --dmg

# Derle, paketle ve hemen aç
./scripts/build-macos.sh --edition plus --open
```

Doğrudan Cargo ile derleme de çalışır:

```bash
cargo build --release -p velt-app                    # Standart (Velt Paper)
cargo build --release -p velt-app --features plus    # Velt+ (3 tema + Plus)
```

### Testleri çalıştırma

Yukarı akış CI kuralıyla aynı şekilde tek iş parçacığıyla çalıştırılır (dil ve tema ayarları süreç genelinde ortaktır):

```bash
cargo test --workspace -- --test-threads=1
cargo test -p velt-core --features plus --lib -- --test-threads=1
cargo test -p velt-app --features plus --bin velt -- --test-threads=1
```

Daha ayrıntılı teknik notlar için: [`docs/macos.md`](docs/macos.md).

---

## Credits (Orijinal Proje ve Teşekkür)

> **Orijinal proje atfı — lütfen çatallama (fork) veya yeniden dağıtımda bu bölümü koruyun.**

Bu depo, aşağıdaki geliştirici tarafından oluşturulan ve açık kaynak olarak paylaşılan **Velt** projesinin **macOS için native portudur**:

- **Orijinal GitHub adresi**: **[github.com/XingLingQAQ/Velt](https://github.com/XingLingQAQ/Velt)**
- **Orijinal geliştirici**: **[XingLingQAQ](https://github.com/XingLingQAQ)** ve Velt katkıcıları
- **Port edilen upstream sürümü**: **`v0.4.1`** (commit [`1c550b92bb4c5b62812413d824adb133a6b4b933`](https://github.com/XingLingQAQ/Velt/tree/1c550b92bb4c5b62812413d824adb133a6b4b933))
- **Lisans**: **MIT License** — orijinal telif hakkı bildirimi ([LICENSE](LICENSE) dosyasında) aynen korunmuştur.

### Orijinal projeye ait olanlar

Velt'in fikri, görsel kimliği, ikon çizimleri, UI/UX tasarımı, üç teması (**Velt Paper**, **Fluent**, **Neutral**), yerleşim sistemi, `painter.rs` çizim hattı, tüm sayfalar, tablolar, animasyonlar, etkileşimler, dil katalogları, durum yönetimi ve Velt+ kural/uyarı mantığı **XingLingQAQ / Velt Contributors**'a aittir. Orijinal projenin Git geçmişi (commit history) bu depoda korunmaktadır.

### Bu portun eklediği katman

macOS'a özgü sistem katmanı: CoreGraphics/CoreText çizim köprüsü ve uyumluluk paketleri, AppKit pencere/girdi/tepsi/kısayol kabuğu, Mach/libproc/IOKit/launchd telemetri ve kontrol modülleri, XNU zone ve kext denetim uyarlayıcıları, Velt+ Unix soket servis sunucusu ve AppleScript/launchd yetki entegrasyonu, kullanıcıya görünen `Mac OS` etiketleri, `.app` paketi ve `.dmg` kurulum imajı üretim betiği ve macOS dokümantasyonu.

---

## Lisans

Orijinal [XingLingQAQ/Velt](https://github.com/XingLingQAQ/Velt) projesiyle aynı şekilde **MIT License** altında dağıtılır. Orijinal telif hakkı bildirimi korunmuştur.
