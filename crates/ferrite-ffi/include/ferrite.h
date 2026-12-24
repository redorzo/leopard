// Ferrite — API C pour Swift. Toutes les fonctions sont bloquantes : appelez-les
// hors du thread principal. Chaque `char *` renvoyé est un JSON
//   {"ok":true,"value":…}  ou  {"ok":false,"error":{"kind":…,"message":…}}
// à libérer avec ferrite_string_free.
//
// ferrite_connect : l'empreinte exigée est, dans l'ordre, `trusted_fingerprint`
// (acceptée explicitement par l'utilisateur), celle déjà épinglée pour l'hôte,
// puis celle du lien. Un lien ne remplace jamais une empreinte épinglée : en cas
// de désaccord, erreur "fingerprint_mismatch" avec "expected", "got" (courtes)
// et "got_fingerprint" (complète, à repasser en trusted_fingerprint seulement
// après confirmation explicite que le serveur a été réinstallé).
#pragma once
#include <stdint.h>

char *ferrite_init(const char *config_dir, const char *device_name);
char *ferrite_connect(const char *link, const char *trusted_fingerprint);
char *ferrite_shares(uint64_t handle);
char *ferrite_list(uint64_t handle, const char *share, const char *path);
char *ferrite_media(uint64_t handle, const char *share, const char *path);
char *ferrite_thumbnail(uint64_t handle, const char *share, const char *path, uint32_t max_px, const char *dest_path);
// `token` non nul : le téléchargement peut être interrompu par ferrite_cancel(token)
// (erreur de kind "cancelled", fichier partiel gardé pour reprendre plus tard).
char *ferrite_download(uint64_t handle, const char *share, const char *path, const char *dest_path, uint64_t token);
void ferrite_cancel(uint64_t token);
void ferrite_disconnect(uint64_t handle);
void ferrite_string_free(char *s);
