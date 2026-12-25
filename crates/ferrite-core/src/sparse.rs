//! Écriture « creuse » : les blocs entièrement nuls ne sont pas écrits mais
//! sautés, ce qui laisse un trou dans le fichier (APFS, ext4, XFS…). Une image
//! disque de 64 Go dont 4 Go sont utilisés n'occupe ainsi qu'environ 4 Go à
//! l'arrivée, et les zéros ne passent jamais par le disque.
//!
//! APFS ne laisse un trou qu'à partir d'environ 16 Mio sautés d'affilée : en
//! dessous, il remplit l'intervalle de zéros (mesuré sous macOS 27). Les
//! grandes zones vides des images disque et des machines virtuelles, le cas qui
//! compte, deviennent bien des trous. Sur un système sans fichiers creux
//! (exFAT, FAT32, HFS+), le noyau remplit de zéros : le contenu est identique
//! dans tous les cas.

use std::fs::File;
use std::io::{self, Seek, SeekFrom, Write};

/// Granularité de détection : multiple des blocs APFS (4 Kio).
const BLOCK: usize = 64 * 1024;

fn is_zero(b: &[u8]) -> bool {
    // Pas de sortie anticipée à l'intérieur d'un pli de 4 Kio : la boucle est
    // vectorisée, et un bloc de données s'arrête dès ses premiers 4 Kio.
    b.chunks(4096).all(|c| c.iter().fold(0u8, |a, &x| a | x) == 0)
}

/// Le bloc qui commence à `at` (ou le morceau final, plus court) est-il nul ?
/// Le morceau final compte aussi : sinon des tampons de taille quelconque
/// écriraient quelques Kio de zéros à chaque fois, et APFS remplirait tout
/// l'intervalle au lieu d'y laisser un trou.
fn zero_block(buf: &[u8], at: usize) -> bool {
    at < buf.len() && is_zero(&buf[at..(at + BLOCK).min(buf.len())])
}

/// Écrit `buf` à la position courante en sautant les blocs nuls.
///
/// Précondition : le fichier se termine à la position courante ou avant
/// (écriture en fin de fichier), pour que les zones sautées se lisent comme
/// des zéros. Appeler [`finish`] une fois tout écrit.
pub fn write(file: &mut File, buf: &[u8]) -> io::Result<()> {
    let mut i = 0;
    while i < buf.len() {
        let mut j = i;
        if zero_block(buf, i) {
            while zero_block(buf, j) {
                j = (j + BLOCK).min(buf.len());
            }
            file.seek(SeekFrom::Current((j - i) as i64))?;
        } else {
            j = (i + BLOCK).min(buf.len());
            while j < buf.len() && !zero_block(buf, j) {
                j = (j + BLOCK).min(buf.len());
            }
            file.write_all(&buf[i..j])?;
        }
        i = j;
    }
    Ok(())
}

/// Donne au fichier sa longueur finale si les derniers blocs ont été sautés.
pub fn finish(file: &mut File) -> io::Result<()> {
    let pos = file.stream_position()?;
    if file.metadata()?.len() < pos {
        file.set_len(pos)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Read;
    use std::os::unix::fs::MetadataExt;

    #[test]
    fn zero_blocks_become_holes_and_content_is_identical() {
        let dir = std::env::temp_dir().join(format!("ferrite-sparse-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("img");

        // 20 Mio de zéros, un octet, un petit intervalle nul non aligné, puis
        // 20 Mio de zéros finaux (APFS : trou à partir d'environ 16 Mio).
        let mut data = vec![0u8; 20 << 20];
        data.push(7);
        data.extend(std::iter::repeat_n(0u8, 300_000));
        data.extend(b"fin");
        data.extend(std::iter::repeat_n(0u8, 20 << 20));

        let mut f = File::create(&path).unwrap();
        // Par morceaux de taille quelconque, comme le réseau.
        for c in data.chunks(1_000_003) {
            write(&mut f, c).unwrap();
        }
        finish(&mut f).unwrap();
        drop(f);

        let mut back = Vec::new();
        File::open(&path).unwrap().read_to_end(&mut back).unwrap();
        assert_eq!(back.len(), data.len());
        assert!(back == data, "contenu différent");
        let md = std::fs::metadata(&path).unwrap();
        assert!(md.blocks() * 512 < 2 << 20, "le fichier devrait être creux : {} octets alloués", md.blocks() * 512);

        // Un tampon sans zéros est écrit tel quel.
        let mut g = File::create(dir.join("plein")).unwrap();
        write(&mut g, b"abc").unwrap();
        finish(&mut g).unwrap();
        assert_eq!(std::fs::read(dir.join("plein")).unwrap(), b"abc");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
