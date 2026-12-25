/* RP2040 with a W25Q16 (2 MiB).
 *
 * The ROM of the chip runs the first 256 bytes of the flash (BOOT2), which switch the flash to
 * its fast mode; the program starts after them. RAM covers the four interleaved banks only:
 * flip-link needs a single block.
 *
 * The last 4 KiB of the flash hold the settings of the board, see src/settings.rs.
 */
MEMORY
{
  BOOT2 : ORIGIN = 0x10000000, LENGTH = 0x100
  FLASH : ORIGIN = 0x10000100, LENGTH = 2048K - 0x100 - 4K
  RAM   : ORIGIN = 0x20000000, LENGTH = 256K
}
