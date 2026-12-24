// Ferrite — API C pour Swift. Toutes les fonctions sont bloquantes : appelez-les
// hors du thread principal. Chaque `char *` renvoyé est un JSON
//   {"ok":true,"value":…}  ou  {"ok":false,"error":{"kind":…,"message":…}}
// à libérer avec ferrite_string_free.
#pragma once
#include <stdint.h>

char *ferrite_init(const char *config_dir, const char *device_name);
char *ferrite_connect(const char *link, const char *trusted_fingerprint);
char *ferrite_shares(uint64_t handle);
char *ferrite_list(uint64_t handle, const char *share, const char *path);
char *ferrite_media(uint64_t handle, const char *share, const char *path);
char *ferrite_thumbnail(uint64_t handle, const char *share, const char *path, uint32_t max_px, const char *dest_path);
char *ferrite_download(uint64_t handle, const char *share, const char *path, const char *dest_path);
void ferrite_disconnect(uint64_t handle);
void ferrite_string_free(char *s);
