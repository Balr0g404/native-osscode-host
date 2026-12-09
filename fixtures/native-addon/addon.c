// Minimal N-API addon for the M4 native-addon fixture (docs/PLAN.md §29): a
// single `greet()` function returning a fixed string, compiled with
// node-gyp before the Rust tests run (see fixtures/native-addon's build
// step in .github/workflows/ci.yml / README.md).

#include <node_api.h>

static napi_value Greet(napi_env env, napi_callback_info info) {
  napi_value result;
  const char *message = "native addon says hi";
  napi_create_string_utf8(env, message, NAPI_AUTO_LENGTH, &result);
  return result;
}

static napi_value Init(napi_env env, napi_value exports) {
  napi_value fn;
  napi_create_function(env, NULL, 0, Greet, NULL, &fn);
  napi_set_named_property(env, exports, "greet", fn);
  return exports;
}

NAPI_MODULE(NODE_GYP_MODULE_NAME, Init)
