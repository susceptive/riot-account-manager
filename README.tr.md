# Riot Account Manager

[English](README.md)

Birden fazla Riot hesabı olanlar için küçük bir Windows uygulaması. Hesaplarını bir kere kaydediyorsun, sonra hesap değiştirmek tek tık: uygulama Riot Client'ı kapatıyor, seçtiğin hesapla giriş yapıyor ve oyunu başlatıyor.

Her şey senin bilgisayarında kalıyor. Şifreler şifreli bir kasada duruyor ve yalnızca Riot Client'a gidiyor. Uygulamanın kurduğu tek diğer bağlantı, yeni sürüm var mı diye GitHub'a bakmak.

<p align="center">
  <img src="docs/screenshots/accounts-dark.png" alt="On iki kayıtlı hesapla Riot Account Manager, koyu tema" width="49%">
  <img src="docs/screenshots/accounts-light.png" alt="On iki kayıtlı hesapla Riot Account Manager, açık tema" width="49%">
</p>

## Özellikler

- İstediğin kadar Riot hesabı arasında tek tıkla geçiş.
- Giriş başarısız olursa (ör. şifre yanlışsa ya da yazılırken araya bir tuş karıştıysa) veya Riot Client yarıda kapatılırsa uygulama bunu bildiriyor ve "Tekrar dene" sunuyor.
- Her hesap kendi oyununu hatırlıyor: League of Legends, VALORANT, Teamfight Tactics, Legends of Runeterra veya 2XKO. Kurulu olmayan ya da güncelleme bekleyen oyunlar gri görünüyor. Kurulu olmayan bir oyunu başlatınca Riot Client üzerinden kurmayı teklif ediyor; bekleyen güncellemeleri kendisi başlatıyor.
- Her hesaba global kısayol (ör. Ctrl+Alt+1): uygulama tepsideyken bile o hesabı başlatıyor. Kasa kilitliyken kısayol sadece kilit ekranını açıyor, ana şifreyi girince hesabı başlatıyor.
- Sıradayken, şampiyon veya ajan seçimindeyken ya da maçtayken hesap değiştirme kapalı. Yanlışlıkla dodge veya maçtan çıkma cezası almazsın. Uygulamayı maçın ortasında açsan bile bunu algılıyor.
- Ana şifreyle korunan şifreli kasa. İstersen "bu bilgisayarda hatırla" ile her açılışta şifre sormuyor.
- Dışa ve içe aktarma: hesaplarını şifreli tek bir dosyayla başka bilgisayara taşıyabilirsin.
- League of Legends ayarlarını (tuş atamaları ve oyun içi ayarlar) bir hesaptan istediğin hesaplara aktarma. Uygulama açıkken kaynak hesapla League of Legends'ı bir kez aç, sonra hedefleri seç. "Şimdi aktar", League of Legends'ı hiç açmamış olanlar dahil her hedefe sırayla giriyor; istersen her hedef ayarları oyunu bir sonraki açışında alıyor. Her ayar geri okunup kontrol ediliyor, hedefin önceki ayarları geri yüklenebiliyor.
- Yayıncı modu takma adları ve kullanıcı adlarını gizliyor, pencereyi OBS, Discord gibi ekran yakalama programlarından saklıyor.
- Sistem tepsisinde "Hesap seç" menüsü, istersen Windows ile birlikte başlama.
- Koyu ve açık tema, 22 dil (Riot Client'ın sunduğu tüm diller), her hesap için avatar.
- Kurulum programı çalıştırmadan kendini güncelliyor: her açılışta yeni sürüm var mı diye bakıyor, varsa kendini yenileyip yeniden açılıyor. Açık kaldığı sürece arka planda bakmaya devam ediyor ve kullanmadığın bir anda güncelleniyor. Yalnızca [susceptive](https://github.com/susceptive) GitHub hesabının yayınladığı sürümleri kabul ediyor; indirilen dosyanın sürümün SHA-256 parmak iziyle eşleşmesi gerekiyor. Bu denetim kapatılamıyor.

## Kurulum

1. [Son sürümden](../../releases/latest) `RiotAccountManager-Setup-x.y.z.exe` dosyasını indir.
2. Çalıştır. Tüm kullanıcılar için ya da sadece kendin için kurabilir, masaüstü kısayolu isteyip istemediğini seçebilirsin.
3. Kurulum dosyası kod imzalı olmadığı için Windows SmartScreen "bilinmeyen yayıncı" uyarısı verebilir. "Ek bilgi"ye, sonra "Yine de çalıştır"a tıkla.

Ya da SmartScreen uyarısı olmadan [winget](https://learn.microsoft.com/windows/package-manager/winget/) ile kur:

```
winget install susceptive.RiotAccountManager
```

Sadece kendin için kurmak istersen sonuna `--scope user` ekle.

Uygulama her zaman yönetici olarak çalışıyor. Çoğu bilgisayarda Riot Client yönetici olarak açılıyor ve Windows, normal bir programın yönetici penceresine yazı yazmasına izin vermiyor.

Kaldırınca program ve "Windows ile başlat" görevi siliniyor. Tekrar kurarsan diye kasan `%APPDATA%\Riot Account Manager` klasöründe kalıyor; onu da silmek istersen klasörü elle sil.

## Kasa nasıl korunuyor

- Hesapların XChaCha20-Poly1305 ile şifreleniyor. Anahtar, ana şifrenden Argon2id ile (256 MiB, 3 tur) üretiliyor.
- Şifreli dosya ayrıca Windows DPAPI ile sarılıyor. Dosyanın bir kopyası başka bilgisayarda veya başka Windows hesabında işe yaramıyor.
- "Bu bilgisayarda hatırla" açıkken anahtar, senin Windows kullanıcın için DPAPI ile saklanıyor. Windows hesabına girebilen herkes uygulamayı açabilir, ortak kullanılan bilgisayarlarda kapalı tut.
- Dışa aktarılan dosyalar aynı şifrelemeyi kendi şifreleriyle kullanıyor, DPAPI yok. Bu yüzden her bilgisayarda içe aktarılabiliyor.

Şifre kurtarma yok. Ana şifreni unutursan tek yol kasayı sıfırlayıp hesapları yeniden eklemek.

## Kaynaktan derleme

Windows 10 veya 11 üzerinde kararlı bir Rust araç zinciri (MSVC veya GNU) gerekiyor.

```
cargo build --release
```

Program `target\release\RiotAccountManager.exe` olarak çıkıyor. Kurulum dosyası için [Inno Setup 6](https://jrsoftware.org/isinfo.php) kurup şunu çalıştır:

```
ISCC.exe installer\setup.iss
```

Testler için `cargo test`.

### Sürüm yayınlama

GitHub sürümüne `susceptive` hesabıyla iki dosyayı da ekle:

- `RiotAccountManager.exe`: uygulamanın kendisi. Uygulama kendini bu dosyayla güncelliyor; eklenmezse güncelleme bulunmuyor.
- `RiotAccountManager-Setup-x.y.z.exe`: ilk kurulumlar ve hâlâ kurulum programıyla güncellenen 0.2.13 ve öncesi için.

Etiket, `Cargo.toml` içindeki sürümle aynı olmalı.

## Notlar

Bu proje Claude (Anthropic) yardımıyla geliştirildi.

İngilizce ve Türkçe dışındaki çeviriler makine desteğiyle yapıldı. Düzeltmeler memnuniyetle karşılanır.

Şifrenin Riot Client'a yazılması otomatik yapılıyor. Bildiğim kadarıyla bu bir kurala aykırı değil, ama Riot hesap yöneticileri hakkında resmi bir açıklama yapmadı. Kullanım sorumluluğu sende.

## Teşekkürler

- İkonlar: [Lucide](https://lucide.dev) (ISC).
- Avatarlar: Microsoft'un [Fluent Emoji](https://github.com/microsoft/fluentui-emoji) seti (MIT).
- Oyun logoları Riot Games'e aittir.

## Lisans

MIT, bkz. [LICENSE](LICENSE).

Riot Account Manager, Riot Games tarafından desteklenmemektedir ve Riot Games'in ya da Riot Games mülklerinin üretimi veya yönetimiyle resmi olarak ilgilenen herhangi birinin görüşlerini yansıtmaz. Riot Games ve ilgili tüm mülkler, Riot Games, Inc.'in ticari markaları veya tescilli ticari markalarıdır.
