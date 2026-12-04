/* Exit 0 when the Vulkan loader exposes a Turnip device, so the session only
 * routes GL through Zink on GPUs Turnip supports. Loads libvulkan at runtime to
 * avoid a link-time dependency.
 *
 * With --gl it checks the next link instead: that OpenGL ES really runs on Zink
 * (GL_RENDERER names zink) under the environment it is started with. Turnip can
 * enumerate a GPU that Zink then refuses, and Mesa falls back to softpipe without
 * a word, which is slower than the distro's own llvmpipe. env.sh runs this probe
 * with the Zink settings applied and only keeps them if it passes. */
#include <dlfcn.h>
#include <stdio.h>
#include <string.h>
#include <strings.h>
#include <vulkan/vulkan.h>


/* The few EGL/GL names the --gl probe needs, so no EGL or GLES headers are required. */
typedef void *EGLDisplay, *EGLConfig, *EGLContext, *EGLSurface;
typedef int EGLint;
typedef unsigned int EGLBoolean, EGLenum;
#define EGL_NONE 0x3038
#define EGL_PLATFORM_SURFACELESS_MESA 0x31DD
#define EGL_OPENGL_ES_API 0x30A0
#define EGL_RENDERABLE_TYPE 0x3040
#define EGL_SURFACE_TYPE 0x3033
#define EGL_OPENGL_ES2_BIT 0x0004
#define EGL_CONTEXT_CLIENT_VERSION 0x3098
#define GL_RENDERER 0x1F01

static int probe_gl(void)
{
   void *egl = dlopen("libEGL.so.1", RTLD_NOW | RTLD_LOCAL);
   if (!egl) {
      fprintf(stderr, "vkprobe: cannot load libEGL.so.1: %s\n", dlerror());
      return 1;
   }
   EGLDisplay (*get_platform_display)(EGLenum, void *, const EGLint *) =
      (EGLDisplay (*)(EGLenum, void *, const EGLint *))dlsym(egl, "eglGetPlatformDisplay");
   EGLBoolean (*initialize)(EGLDisplay, EGLint *, EGLint *) =
      (EGLBoolean (*)(EGLDisplay, EGLint *, EGLint *))dlsym(egl, "eglInitialize");
   EGLBoolean (*bind_api)(EGLenum) = (EGLBoolean (*)(EGLenum))dlsym(egl, "eglBindAPI");
   EGLBoolean (*choose_config)(EGLDisplay, const EGLint *, EGLConfig *, EGLint, EGLint *) =
      (EGLBoolean (*)(EGLDisplay, const EGLint *, EGLConfig *, EGLint, EGLint *))
         dlsym(egl, "eglChooseConfig");
   EGLContext (*create_context)(EGLDisplay, EGLConfig, EGLContext, const EGLint *) =
      (EGLContext (*)(EGLDisplay, EGLConfig, EGLContext, const EGLint *))
         dlsym(egl, "eglCreateContext");
   EGLBoolean (*make_current)(EGLDisplay, EGLSurface, EGLSurface, EGLContext) =
      (EGLBoolean (*)(EGLDisplay, EGLSurface, EGLSurface, EGLContext))
         dlsym(egl, "eglMakeCurrent");
   void *(*get_proc)(const char *) = (void *(*)(const char *))dlsym(egl, "eglGetProcAddress");
   if (!get_platform_display || !initialize || !bind_api || !choose_config ||
       !create_context || !make_current || !get_proc) {
      fprintf(stderr, "vkprobe: libEGL.so.1 lacks an entry point the probe needs\n");
      return 1;
   }

   EGLDisplay dpy = get_platform_display(EGL_PLATFORM_SURFACELESS_MESA, NULL, NULL);
   EGLint major, minor;
   if (!dpy || !initialize(dpy, &major, &minor)) {
      fprintf(stderr, "vkprobe: eglInitialize failed on the surfaceless platform\n");
      return 1;
   }
   if (!bind_api(EGL_OPENGL_ES_API)) {
      fprintf(stderr, "vkprobe: eglBindAPI(OpenGL ES) failed\n");
      return 1;
   }
   /* No surfaces on the surfaceless platform: without this, the default (window-capable)
    * request matches no config at all. */
   const EGLint config_attribs[] = {EGL_SURFACE_TYPE, 0, EGL_RENDERABLE_TYPE,
                                    EGL_OPENGL_ES2_BIT, EGL_NONE};
   const EGLint context_attribs[] = {EGL_CONTEXT_CLIENT_VERSION, 2, EGL_NONE};
   EGLConfig config;
   EGLint count = 0;
   if (!choose_config(dpy, config_attribs, &config, 1, &count) || count < 1) {
      fprintf(stderr, "vkprobe: no OpenGL ES 2 EGL config\n");
      return 1;
   }
   EGLContext context = create_context(dpy, config, NULL, context_attribs);
   if (!context || !make_current(dpy, NULL, NULL, context)) {
      fprintf(stderr, "vkprobe: cannot make an OpenGL ES context current\n");
      return 1;
   }
   const unsigned char *(*get_string)(unsigned int) =
      (const unsigned char *(*)(unsigned int))get_proc("glGetString");
   const char *renderer = get_string ? (const char *)get_string(GL_RENDERER) : NULL;
   if (!renderer) {
      fprintf(stderr, "vkprobe: glGetString(GL_RENDERER) returned nothing\n");
      return 1;
   }
   fprintf(stderr, "vkprobe: GL_RENDERER: %s\n", renderer);
   for (const char *p = renderer; *p; p++) {
      if (strncasecmp(p, "zink", 4) == 0) {
         puts(renderer);
         return 0;
      }
   }
   fprintf(stderr, "vkprobe: OpenGL is not running on Zink\n");
   return 1;
}

int main(int argc, char **argv)
{
   if (argc > 1 && strcmp(argv[1], "--gl") == 0)
      return probe_gl();

   void *lib = dlopen("libvulkan.so.1", RTLD_NOW | RTLD_LOCAL);
   if (!lib) {
      fprintf(stderr, "vkprobe: cannot load libvulkan.so.1: %s\n", dlerror());
      return 1;
   }

   PFN_vkGetInstanceProcAddr gipa =
      (PFN_vkGetInstanceProcAddr)dlsym(lib, "vkGetInstanceProcAddr");
   if (!gipa) {
      fprintf(stderr, "vkprobe: libvulkan.so.1 has no vkGetInstanceProcAddr\n");
      return 1;
   }

   PFN_vkCreateInstance create_instance =
      (PFN_vkCreateInstance)gipa(NULL, "vkCreateInstance");
   VkApplicationInfo app = {
      .sType = VK_STRUCTURE_TYPE_APPLICATION_INFO,
      .pApplicationName = "androlomiri-vkprobe",
      .apiVersion = VK_API_VERSION_1_1,
   };
   VkInstanceCreateInfo info = {
      .sType = VK_STRUCTURE_TYPE_INSTANCE_CREATE_INFO,
      .pApplicationInfo = &app,
   };
   VkInstance instance;
   VkResult created = create_instance ? create_instance(&info, NULL, &instance)
                                      : VK_ERROR_INITIALIZATION_FAILED;
   if (created != VK_SUCCESS) {
      fprintf(stderr, "vkprobe: vkCreateInstance failed (VkResult %d)\n", (int)created);
      return 1;
   }

   PFN_vkEnumeratePhysicalDevices enumerate =
      (PFN_vkEnumeratePhysicalDevices)gipa(instance, "vkEnumeratePhysicalDevices");
   PFN_vkGetPhysicalDeviceProperties properties =
      (PFN_vkGetPhysicalDeviceProperties)gipa(instance, "vkGetPhysicalDeviceProperties");
   VkPhysicalDevice devices[8];
   uint32_t count = 8;
   int found = 0;
   if (enumerate && properties && enumerate(instance, &count, devices) >= 0) {
      for (uint32_t i = 0; i < count; i++) {
         VkPhysicalDeviceProperties props;
         properties(devices[i], &props);
         fprintf(stderr, "vkprobe: device %u: %s\n", i, props.deviceName);
         if (strncmp(props.deviceName, "Turnip", 6) == 0) {
            puts(props.deviceName);
            found = 1;
         }
      }
   }

   if (!found)
      fprintf(stderr, "vkprobe: no Turnip device among %u Vulkan device(s)\n", count);

   PFN_vkDestroyInstance destroy =
      (PFN_vkDestroyInstance)gipa(instance, "vkDestroyInstance");
   if (destroy)
      destroy(instance, NULL);
   return found ? 0 : 1;
}
