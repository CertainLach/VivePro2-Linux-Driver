#include <windows.h>

#include <array>
#include <chrono>
#include <cstdint>
#include <cstring>
#include <exception>
#include <filesystem>
#include <iomanip>
#include <iostream>
#include <sstream>
#include <string>
#include <thread>

namespace {

using HVRInit = int(__cdecl*)(int);
using HVRGetGenericInterface = void*(__cdecl*)(const char*, int*);
using HVRShutdown = void(__cdecl*)();
using HTCInternalCall = void(__cdecl*)(void*, uint32_t, void*, uint32_t);
using HTCMessage = std::array<unsigned char, 0x208>;

struct ScopedHandle {
	HANDLE value = INVALID_HANDLE_VALUE;
	~ScopedHandle() {
		if (value != INVALID_HANDLE_VALUE && value != nullptr) {
			CloseHandle(value);
		}
	}
};

class PipeReader {
public:
	explicit PipeReader(HANDLE pipe) : pipe_(pipe), thread_([pipe] {
		std::array<unsigned char, 65536> buffer{};
		for (;;) {
			DWORD bytesRead = 0;
			if (!ReadFile(pipe, buffer.data(), static_cast<DWORD>(buffer.size()), &bytesRead, nullptr)) {
				break;
			}
			std::ostringstream message;
			message << "Compositor pipe received " << bytesRead << " bytes: " << std::hex << std::setfill('0');
			const DWORD dumpLength = bytesRead < 256 ? bytesRead : 256;
			for (DWORD i = 0; i < dumpLength; ++i) {
				message << std::setw(2) << static_cast<unsigned>(buffer[i]);
			}
			std::cout << message.str() << std::endl;
		}
	}) {
	}

	~PipeReader() {
		CancelIoEx(pipe_, nullptr);
		if (thread_.joinable()) {
			thread_.join();
		}
	}

private:
	HANDLE pipe_;
	std::thread thread_;
};

constexpr DWORD kLoadFlags = LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_DEFAULT_DIRS;

uint32_t GetU32(const HTCMessage& message, size_t offset) {
	uint32_t value;
	std::memcpy(&value, message.data() + offset, sizeof(value));
	return value;
}

void SetU32(HTCMessage& message, size_t offset, uint32_t value) {
	std::memcpy(message.data() + offset, &value, sizeof(value));
}

void Hold(int seconds) {
	std::cout << "Holding HTC initialization for " << seconds
		<< " seconds; check the headset backlight now." << std::endl;
	for (int elapsed = 0; elapsed < seconds; ++elapsed) {
		std::this_thread::sleep_for(std::chrono::seconds(1));
	}
}

int InitializeWithRetry(HVRInit init, HVRShutdown shutdown, int applicationType) {
	int result = init(applicationType);
	std::cout << "HVR_Init(" << applicationType << ") = " << result << std::endl;
	for (int attempt = 1; result == 118 && attempt < 5; ++attempt) {
		std::cout << "Retrying settings initialization after error 118 (attempt "
			<< attempt + 1 << " of 5)" << std::endl;
		shutdown();
		std::this_thread::sleep_for(std::chrono::seconds(2));
		result = init(applicationType);
		std::cout << "HVR_Init(" << applicationType << ") = " << result << std::endl;
	}
	return result;
}

int RunDirectStartup(
	HVRInit init,
	HVRGetGenericInterface getInterface,
	HVRShutdown shutdown,
	int holdSeconds) {
	int initResult = InitializeWithRetry(init, shutdown, 3);
	if (initResult != 0) {
		shutdown();
		return 3;
	}

	int systemError = -1;
	int settingsError = -1;
	int internalError = -1;
	void* system = getInterface("IHVRSYSTEM_001", &systemError);
	void* settings = getInterface("IHVRSETTINGS_001", &settingsError);
	void* systemInternal = getInterface("I_HTC_VR_SYSTEM_001_Internal", &internalError);
	std::cout << "IHVRSYSTEM_001 = " << system << ", error = " << systemError << std::endl;
	std::cout << "IHVRSETTINGS_001 = " << settings << ", error = " << settingsError << std::endl;
	std::cout << "I_HTC_VR_SYSTEM_001_Internal = " << systemInternal
		<< ", error = " << internalError << std::endl;
	if (system == nullptr || settings == nullptr || systemInternal == nullptr) {
		shutdown();
		return 5;
	}

	constexpr wchar_t compositorPipeName[] = L"\\\\.\\pipe\\VRSERVER_COMPOSITOR_PIPE";
	WaitNamedPipeW(compositorPipeName, 5000);
	ScopedHandle compositorPipe;
	compositorPipe.value = CreateFileW(compositorPipeName, GENERIC_READ | GENERIC_WRITE,
		0, nullptr, OPEN_EXISTING, 0, nullptr);
	if (compositorPipe.value == INVALID_HANDLE_VALUE) {
		std::cerr << "Compositor pipe connection failed: " << GetLastError() << std::endl;
		shutdown();
		return 10;
	}
	std::cout << "Compositor pipe connected for process " << GetCurrentProcessId() << std::endl;
	PipeReader pipeReader(compositorPipe.value);

	HTCInternalCall internalCall = nullptr;
	std::memcpy(&internalCall, static_cast<unsigned char*>(systemInternal) + 0x20, sizeof(internalCall));
	if (internalCall == nullptr) {
		std::cerr << "Internal system call at +0x20 is null" << std::endl;
		shutdown();
		return 6;
	}

	HTCMessage displayMode{};
	SetU32(displayMode, 0, 0x3000d);
	internalCall(displayMode.data(), static_cast<uint32_t>(displayMode.size()),
		displayMode.data(), static_cast<uint32_t>(displayMode.size()));
	const uint32_t display = GetU32(displayMode, 0x0c);
	const uint32_t direct = GetU32(displayMode, 0x10);
	std::cout << "Display-mode command 0x3000d: display = " << display
		<< ", direct = " << direct << std::endl;
	if (display != 1 || direct != 1) {
		std::cout << "Continuing with DirectMode registration despite the reported display mode" << std::endl;
	}

	initResult = InitializeWithRetry(init, shutdown, 20);
	if (initResult != 0) {
		shutdown();
		return 8;
	}

	int compositorError = -1;
	int compositorInternalError = -1;
	void* compositor = getInterface("IHVRCOMPOSITOR_001", &compositorError);
	void* compositorInternal = getInterface(
		"I_HTC_VR_COMPOSITOR_001_Internal", &compositorInternalError);
	std::cout << "IHVRCOMPOSITOR_001 = " << compositor
		<< ", error = " << compositorError << std::endl;
	std::cout << "I_HTC_VR_COMPOSITOR_001_Internal = " << compositorInternal
		<< ", error = " << compositorInternalError << std::endl;
	if (compositor == nullptr || compositorInternal == nullptr) {
		shutdown();
		return 9;
	}

	HTCMessage connection{};
	SetU32(connection, 0, 0x40002);
	SetU32(connection, 0x0c, GetCurrentProcessId());
	internalCall(connection.data(), static_cast<uint32_t>(connection.size()),
		connection.data(), static_cast<uint32_t>(connection.size()));
	std::cout << "Sent connection command 0x40002 for process " << GetCurrentProcessId()
		<< ", result = " << GetU32(connection, 0x08) << std::endl;

	HTCMessage connectedMode{};
	SetU32(connectedMode, 0, 0x3000d);
	internalCall(connectedMode.data(), static_cast<uint32_t>(connectedMode.size()),
		connectedMode.data(), static_cast<uint32_t>(connectedMode.size()));
	std::cout << "Display mode after connection: display = " << GetU32(connectedMode, 0x0c)
		<< ", direct = " << GetU32(connectedMode, 0x10) << std::endl;

	Hold(holdSeconds);
	shutdown();
	std::cout << "HVR_ShutDown() completed" << std::endl;
	return 0;
}

} // namespace

int main(int argc, char** argv) {
	try {
		const std::filesystem::path defaultApiPath =
			R"(C:\Program Files (x86)\Steam\steamapps\common\VIVEDriver\App\ViveVRRuntime\ViveVR_openvr_driver\ViveVR\bin\win64\ViveVR_api.dll)";
		const std::filesystem::path apiPath = argc > 1 ? std::filesystem::path(argv[1]) : defaultApiPath;
		const int applicationType = argc > 2 ? std::stoi(argv[2]) : 3;
		const int holdSeconds = argc > 3 ? std::stoi(argv[3]) : 45;
		const bool queryInterfaces = argc <= 4 || std::string(argv[4]) != "--init-only";

		std::cout << "Loading " << apiPath.string() << std::endl;
		HMODULE api = LoadLibraryExW(apiPath.c_str(), nullptr, kLoadFlags);
		if (api == nullptr) {
			std::cerr << "LoadLibraryExW failed: " << GetLastError() << std::endl;
			return 1;
		}

		const auto init = reinterpret_cast<HVRInit>(GetProcAddress(api, "HVR_Init"));
		const auto getInterface = reinterpret_cast<HVRGetGenericInterface>(
			GetProcAddress(api, "HVR_GetGenericInterface"));
		const auto shutdown = reinterpret_cast<HVRShutdown>(GetProcAddress(api, "HVR_ShutDown"));
		if (init == nullptr || getInterface == nullptr || shutdown == nullptr) {
			std::cerr << "Export resolution failed: HVR_Init=" << static_cast<const void*>(init)
				<< " HVR_GetGenericInterface=" << static_cast<const void*>(getInterface)
				<< " HVR_ShutDown=" << static_cast<const void*>(shutdown)
				<< " GetLastError=" << GetLastError() << std::endl;
			FreeLibrary(api);
			return 2;
		}

		if (argc > 4 && std::string(argv[4]) == "--direct-startup") {
			const int result = RunDirectStartup(init, getInterface, shutdown, holdSeconds);
			FreeLibrary(api);
			return result;
		}

		const int initResult = init(applicationType);
		std::cout << "HVR_Init(" << applicationType << ") = " << initResult << std::endl;
		if (initResult != 0) {
			shutdown();
			FreeLibrary(api);
			return 3;
		}

		if (queryInterfaces) {
			const char* interfaceNames[] = {
				"IHVRSYSTEM_001",
				"IHVRSETTINGS_001",
				"I_HTC_VR_SYSTEM_001_Internal",
			};
			for (const char* name : interfaceNames) {
				int error = -1;
				void* interfacePointer = getInterface(name, &error);
				std::cout << "HVR_GetGenericInterface(" << name << ") = " << interfacePointer
					<< ", error = " << error << std::endl;
			}
		} else {
			std::cout << "Interface queries skipped (--init-only)" << std::endl;
		}

		std::cout << "Holding HTC initialization for " << holdSeconds
			<< " seconds; check the headset backlight now." << std::endl;
		for (int elapsed = 0; elapsed < holdSeconds; ++elapsed) {
			std::this_thread::sleep_for(std::chrono::seconds(1));
		}

		shutdown();
		std::cout << "HVR_ShutDown() completed" << std::endl;
		FreeLibrary(api);
		return 0;
	} catch (const std::exception& error) {
		std::cerr << "Probe error: " << error.what() << std::endl;
		return 4;
	}
}
