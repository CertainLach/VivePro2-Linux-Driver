#include <windows.h>

#include <algorithm>
#include <cstddef>
#include <cstdint>
#include <cstring>
#include <filesystem>
#include <memory>
#include <mutex>
#include <sstream>
#include <string>
#include <unordered_map>
#include <vector>

namespace {

constexpr int VRInitError_None = 0;
constexpr int VRInitError_Init_FileNotFound = 103;
constexpr int VRInitError_Init_FactoryNotFound = 104;

HMODULE g_module = nullptr;
HMODULE g_realModule = nullptr;
std::once_flag g_loadOnce;
std::mutex g_mutex;

struct IVRDriverLog {
	virtual void Log(const char* message) = 0;
};

IVRDriverLog* g_driverLog = nullptr;

void Log(const std::string& message) {
	const std::string prefixed = "DirectMode009 proxy: " + message;
	OutputDebugStringA((prefixed + "\n").c_str());
	if (g_driverLog != nullptr) {
		g_driverLog->Log(prefixed.c_str());
	}
}

struct IVRDriverContext {
	virtual void* GetGenericInterface(const char* interfaceVersion, int* error) = 0;
	virtual uint64_t GetDriverHandle() = 0;
};

struct HmdMatrix34_t {
	float m[3][4];
};

struct HmdMatrix44_t {
	float m[4][4];
};

struct VRTextureBounds_t {
	float uMin;
	float vMin;
	float uMax;
	float vMax;
};

struct SwapTextureSetDesc_t {
	uint32_t width;
	uint32_t height;
	uint32_t format;
	uint32_t sampleCount;
};

struct SwapTextureSet_t {
	uint64_t handles[3];
	uint32_t flags;
};

struct SubmitLayerPerEye007_t {
	uint64_t texture;
	uint64_t depthTexture;
	VRTextureBounds_t bounds;
	HmdMatrix44_t projection;
	HmdMatrix34_t pose;
};

struct SubmitLayerPerEye009_t {
	uint64_t texture;
	uint64_t depthTexture;
	VRTextureBounds_t bounds;
	HmdMatrix44_t projection;
	HmdMatrix34_t pose;
	float posePredictionTimeInSecondsFromNow;
};

struct Throttling_t {
	uint32_t framesToThrottle;
	uint32_t additionalFramesToPredict;
};

struct DriverDirectMode_FrameTiming {
	uint32_t size;
	uint32_t numFramePresents;
	uint32_t numMisPresented;
	uint32_t numDroppedFrames;
	uint32_t reprojectionFlags;
};

static_assert(sizeof(SubmitLayerPerEye007_t) == 144);
static_assert(sizeof(SubmitLayerPerEye009_t) == 152);
static_assert(offsetof(SubmitLayerPerEye009_t, posePredictionTimeInSecondsFromNow) == 144);

struct IVRDriverDirectModeComponent007 {
	virtual void CreateSwapTextureSet(uint32_t pid, const SwapTextureSetDesc_t* desc, SwapTextureSet_t* outSet) = 0;
	virtual void DestroySwapTextureSet(uint64_t sharedTextureHandle) = 0;
	virtual void DestroyAllSwapTextureSets(uint32_t pid) = 0;
	virtual void GetNextSwapTextureSetIndex(uint64_t sharedTextureHandles[2], uint32_t (*indices)[2]) = 0;
	virtual void SubmitLayer(const SubmitLayerPerEye007_t (&perEye)[2]) = 0;
	virtual void Present(uint64_t syncTexture) = 0;
	virtual void PostPresent(const Throttling_t* throttling) = 0;
	virtual void GetFrameTiming(DriverDirectMode_FrameTiming* timing) = 0;
};

struct IVRDriverDirectModeComponent009 {
	virtual void CreateSwapTextureSet(uint32_t pid, const SwapTextureSetDesc_t* desc, SwapTextureSet_t* outSet) = 0;
	virtual void DestroySwapTextureSet(uint64_t sharedTextureHandle) = 0;
	virtual void DestroyAllSwapTextureSets(uint32_t pid) = 0;
	virtual void GetNextSwapTextureSetIndex(uint64_t sharedTextureHandles[2], uint32_t (*indices)[2]) = 0;
	virtual void SubmitLayer(const SubmitLayerPerEye009_t (&perEye)[2]) = 0;
	virtual void Present(uint64_t syncTexture) = 0;
	virtual void PostPresent(const Throttling_t* throttling) = 0;
	virtual void GetFrameTiming(DriverDirectMode_FrameTiming* timing) = 0;
};

class DirectMode009 final : public IVRDriverDirectModeComponent009 {
public:
	explicit DirectMode009(IVRDriverDirectModeComponent007* real) : real_(real) {
		Log("wrapping HTC DirectMode 007 as 009");
	}

	void CreateSwapTextureSet(uint32_t pid, const SwapTextureSetDesc_t* desc, SwapTextureSet_t* outSet) override {
		real_->CreateSwapTextureSet(pid, desc, outSet);
	}

	void DestroySwapTextureSet(uint64_t sharedTextureHandle) override {
		real_->DestroySwapTextureSet(sharedTextureHandle);
	}

	void DestroyAllSwapTextureSets(uint32_t pid) override {
		real_->DestroyAllSwapTextureSets(pid);
	}

	void GetNextSwapTextureSetIndex(uint64_t sharedTextureHandles[2], uint32_t (*indices)[2]) override {
		real_->GetNextSwapTextureSetIndex(sharedTextureHandles, indices);
	}

	void SubmitLayer(const SubmitLayerPerEye009_t (&perEye)[2]) override {
		if (loggedSubmits_ < 4) {
			std::ostringstream message;
			message << "SubmitLayer 009 prediction times " << perEye[0].posePredictionTimeInSecondsFromNow
				<< ", " << perEye[1].posePredictionTimeInSecondsFromNow;
			Log(message.str());
			++loggedSubmits_;
		}
		SubmitLayerPerEye007_t converted[2]{};
		for (size_t i = 0; i < 2; ++i) {
			std::memcpy(&converted[i], &perEye[i], sizeof(SubmitLayerPerEye007_t));
		}
		real_->SubmitLayer(converted);
	}

	void Present(uint64_t syncTexture) override {
		++presentCount_;
		real_->Present(syncTexture);
	}

	void PostPresent(const Throttling_t* throttling) override {
		if (loggedThrottling_ < 16 && throttling != nullptr) {
			std::ostringstream message;
			message << "PostPresent throttle " << throttling->framesToThrottle
				<< ", additional prediction " << throttling->additionalFramesToPredict;
			Log(message.str());
			++loggedThrottling_;
		}
		real_->PostPresent(throttling);
	}

	void GetFrameTiming(DriverDirectMode_FrameTiming* timing) override {
		real_->GetFrameTiming(timing);
		if (timing == nullptr) {
			return;
		}
		if (loggedFlags_ < 16) {
			std::ostringstream message;
			message << "frame timing size " << timing->size << ", presents " << timing->numFramePresents
				<< ", mis-presented " << timing->numMisPresented << ", dropped " << timing->numDroppedFrames
				<< ", flags 0x" << std::hex << timing->reprojectionFlags << std::dec
				<< ", proxy presents " << presentCount_;
			Log(message.str());
			++loggedFlags_;
		}
		timing->reprojectionFlags = 0;
	}

private:
	IVRDriverDirectModeComponent007* real_;
	uint64_t presentCount_ = 0;
	uint32_t loggedSubmits_ = 0;
	uint32_t loggedThrottling_ = 0;
	uint32_t loggedFlags_ = 0;
};

bool PatchSlot(void* object, size_t index, void* hook, void** original) {
	if (object == nullptr) {
		return false;
	}
	void*** vtable = reinterpret_cast<void***>(object);
	void** slot = &(*vtable)[index];
	if (*slot == hook) {
		return true;
	}
	*original = *slot;
	DWORD oldProtection = 0;
	if (!VirtualProtect(slot, sizeof(void*), PAGE_EXECUTE_READWRITE, &oldProtection)) {
		return false;
	}
	*slot = hook;
	DWORD ignored = 0;
	VirtualProtect(slot, sizeof(void*), oldProtection, &ignored);
	return true;
}

using ProviderInitFn = int(__fastcall*)(void*, IVRDriverContext*);
using ProviderGetInterfaceVersionsFn = const char**(__fastcall*)(void*);
using TrackedDeviceAdded = bool(__fastcall*)(void*, const char*, int, void*);
using GetComponent = void*(__fastcall*)(void*, const char*);

ProviderInitFn g_originalProviderInit = nullptr;
ProviderGetInterfaceVersionsFn g_originalGetInterfaceVersions = nullptr;
TrackedDeviceAdded g_originalTrackedDeviceAdded = nullptr;
std::unordered_map<void*, GetComponent> g_originalGetComponents;
std::unordered_map<void*, std::unique_ptr<DirectMode009>> g_directModeWrappers;
std::vector<const char*> g_interfaceVersions;

void* __fastcall DeviceGetComponent(void* self, const char* name) {
	void*** vtable = reinterpret_cast<void***>(self);
	GetComponent original = nullptr;
	{
		std::lock_guard<std::mutex> lock(g_mutex);
		const auto found = g_originalGetComponents.find(*vtable);
		if (found != g_originalGetComponents.end()) {
			original = found->second;
		}
	}
	if (original == nullptr) {
		return nullptr;
	}
	if (std::strcmp(name, "IVRDriverDirectModeComponent_009") != 0) {
		return original(self, name);
	}

	auto* real = static_cast<IVRDriverDirectModeComponent007*>(original(self, "IVRDriverDirectModeComponent_007"));
	if (real == nullptr) {
		real = static_cast<IVRDriverDirectModeComponent007*>(original(self, "IVRDriverDirectModeComponent_008"));
	}
	if (real == nullptr) {
		Log("HTC device has no DirectMode 007/008 component");
		return nullptr;
	}
	std::lock_guard<std::mutex> lock(g_mutex);
	auto& wrapper = g_directModeWrappers[self];
	if (!wrapper) {
		wrapper = std::make_unique<DirectMode009>(real);
	}
	return wrapper.get();
}

void HookDevice(void* device) {
	if (device == nullptr) {
		return;
	}
	void*** vtable = reinterpret_cast<void***>(device);
	std::lock_guard<std::mutex> lock(g_mutex);
	if (g_originalGetComponents.find(*vtable) != g_originalGetComponents.end()) {
		return;
	}
	void* original = nullptr;
	if (PatchSlot(device, 3, reinterpret_cast<void*>(&DeviceGetComponent), &original)) {
		g_originalGetComponents[*vtable] = static_cast<GetComponent>(original);
	}
}

bool __fastcall HostTrackedDeviceAdded(void* self, const char* serial, int deviceClass, void* driver) {
	if (deviceClass == 1 || deviceClass == 5) {
		HookDevice(driver);
	}
	return g_originalTrackedDeviceAdded(self, serial, deviceClass, driver);
}

void HookHost(IVRDriverContext* context) {
	int error = VRInitError_None;
	void* host = context->GetGenericInterface("IVRServerDriverHost_006", &error);
	if (host == nullptr || error != VRInitError_None || g_originalTrackedDeviceAdded != nullptr) {
		return;
	}
	void* original = nullptr;
	if (PatchSlot(host, 0, reinterpret_cast<void*>(&HostTrackedDeviceAdded), &original)) {
		g_originalTrackedDeviceAdded = static_cast<TrackedDeviceAdded>(original);
	}
}

int __fastcall ProviderInit(void* self, IVRDriverContext* context) {
	int error = VRInitError_None;
	if (g_driverLog == nullptr) {
		g_driverLog = static_cast<IVRDriverLog*>(context->GetGenericInterface("IVRDriverLog_001", &error));
	}
	Log("provider Init");
	HookHost(context);
	return g_originalProviderInit(self, context);
}

const char** __fastcall ProviderGetInterfaceVersions(void* self) {
	const char** versions = g_originalGetInterfaceVersions(self);
	if (versions == nullptr || !g_interfaceVersions.empty()) {
		return versions;
	}
	for (size_t i = 0; versions[i] != nullptr; ++i) {
		if (std::strncmp(versions[i], "IVRDriverDirectModeComponent_", 29) == 0) {
			g_interfaceVersions.push_back("IVRDriverDirectModeComponent_009");
		} else {
			g_interfaceVersions.push_back(versions[i]);
		}
	}
	g_interfaceVersions.push_back(nullptr);
	Log("advertising IVRDriverDirectModeComponent_009");
	return g_interfaceVersions.data();
}

void HookProvider(void* provider) {
	if (provider == nullptr) {
		return;
	}
	if (g_originalProviderInit == nullptr) {
		void* original = nullptr;
		if (PatchSlot(provider, 0, reinterpret_cast<void*>(&ProviderInit), &original)) {
			g_originalProviderInit = static_cast<ProviderInitFn>(original);
		}
	}
	if (g_originalGetInterfaceVersions == nullptr) {
		void* original = nullptr;
		if (PatchSlot(provider, 2, reinterpret_cast<void*>(&ProviderGetInterfaceVersions), &original)) {
			g_originalGetInterfaceVersions = static_cast<ProviderGetInterfaceVersionsFn>(original);
		}
	}
}

using RealFactory = void*(__cdecl*)(const char*, int*);
RealFactory g_realFactory = nullptr;

void LoadRealFactory() {
	std::wstring path(MAX_PATH, L'\0');
	const DWORD length = GetModuleFileNameW(g_module, path.data(), static_cast<DWORD>(path.size()));
	if (length == 0 || length == path.size()) {
		return;
	}
	path.resize(length);
	std::filesystem::path realPath = std::filesystem::path(path).parent_path();
	realPath = realPath / ".." / ".." / "real" / "bin" / "win64" / "driver_viveVR_real.dll";
	realPath = std::filesystem::weakly_canonical(realPath);
	g_realModule = LoadLibraryExW(realPath.c_str(), nullptr, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS);
	if (g_realModule == nullptr) {
		Log("failed to load " + realPath.string() + ", error " + std::to_string(GetLastError()));
		return;
	}
	g_realFactory = reinterpret_cast<RealFactory>(GetProcAddress(g_realModule, "HmdDriverFactory"));
}

} // namespace

extern "C" __declspec(dllexport) void* __cdecl HmdDriverFactory(const char* interfaceName, int* error) {
	std::call_once(g_loadOnce, LoadRealFactory);
	if (g_realFactory == nullptr) {
		if (error != nullptr) {
			*error = VRInitError_Init_FactoryNotFound;
		}
		return nullptr;
	}
	void* result = g_realFactory(interfaceName, error);
	if (result != nullptr && std::strcmp(interfaceName, "IServerTrackedDeviceProvider_004") == 0) {
		HookProvider(result);
	}
	return result;
}

BOOL APIENTRY DllMain(HMODULE module, DWORD reason, LPVOID) {
	if (reason == DLL_PROCESS_ATTACH) {
		g_module = module;
		DisableThreadLibraryCalls(module);
	}
	return TRUE;
}
