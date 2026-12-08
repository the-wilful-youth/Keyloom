#ifndef CKEYLOOM_SQLITE_H
#define CKEYLOOM_SQLITE_H
#include <sqlite3.h>

/// Fixed-argument wrapper for the C-variadic sqlite3_db_config(db, op, int value, int *out), which Swift can't call.
int keyloom_sqlite3_db_config_int(sqlite3 *db, int op, int value, int *out);

#endif
