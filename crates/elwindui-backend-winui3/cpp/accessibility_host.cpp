// Narrow XAML AutomationPeer projection for the Core-owned semantic accessibility tree.
//
// No role, state, ID lifetime, traversal, or application action is decided here. Those values are
// supplied by the copied-value callback ABI in accessibility_host.h. The host peer enumerates only
// virtual semantic children, which prevents the native rendering controls in Canvas.Children from
// becoming a second public automation tree.

#include "accessibility_host.h"
#include "SemanticPeer.g.h"

#include <algorithm>
#include <cstdarg>
#include <cstdio>
#include <cstdlib>
#include <fstream>
#include <limits>
#include <map>
#include <memory>
#include <mutex>
#include <optional>
#include <string>
#include <utility>
#include <vector>
#include <winrt/Microsoft.UI.Xaml.Automation.Provider.h>
#include <winrt/Microsoft.UI.Xaml.Automation.Peers.h>
#include <winrt/Microsoft.UI.Xaml.Controls.h>
#include <winrt/Microsoft.UI.Xaml.h>
#include <winrt/Windows.Foundation.Collections.h>
#include <winrt/Windows.Foundation.h>

using namespace winrt;
using namespace winrt::Microsoft::UI::Xaml;
using namespace winrt::Microsoft::UI::Xaml::Controls;
using namespace winrt::Microsoft::UI::Xaml::Automation::Peers;

namespace XamlAutomation = winrt::Microsoft::UI::Xaml::Automation;
namespace XamlProvider = winrt::Microsoft::UI::Xaml::Automation::Provider;

namespace {

struct CanvasBridgeState {
    ElwinduiAccessibilityCallbacks callbacks{};
    std::map<std::uint64_t, AutomationPeer> peers;
    std::optional<AutomationPeer> root_peer;
};

std::map<void*, std::shared_ptr<CanvasBridgeState>> g_bridges;

constexpr std::uint32_t kStateDisabled = 1u << 0;
constexpr std::uint32_t kStateFocused = 1u << 1;
constexpr std::uint32_t kStateCheckedOn = 1u << 2;
constexpr std::uint32_t kStateSelected = 1u << 4;
constexpr std::uint32_t kStateReadOnly = 1u << 5;
constexpr std::uint32_t kStateCheckedMixed = 1u << 6;
constexpr std::uint32_t kActionActivateCode = 0;
constexpr std::uint32_t kActionIncrementCode = 1;
constexpr std::uint32_t kActionDecrementCode = 2;
constexpr std::uint32_t kActionSetValueCode = 3;
constexpr std::uint32_t kActionSetTextCode = 4;
constexpr std::uint32_t kActionFocusCode = 5;
constexpr std::uint32_t kActionExpandCode = 6;
constexpr std::uint32_t kActionCollapseCode = 7;
constexpr std::uint32_t kActionSelectCode = 8;

static_assert(kActionActivateCode == 0);
static_assert(kActionIncrementCode == 1);
static_assert(kActionDecrementCode == 2);
static_assert(kActionSetValueCode == 3);
static_assert(kActionSetTextCode == 4);
static_assert(kActionFocusCode == 5);
static_assert(kActionExpandCode == 6);
static_assert(kActionCollapseCode == 7);
static_assert(kActionSelectCode == 8);

constexpr std::uint32_t kPatternInvoke = 1u << 0;
constexpr std::uint32_t kPatternToggle = 1u << 1;
constexpr std::uint32_t kPatternRangeValue = 1u << 2;
constexpr std::uint32_t kPatternValue = 1u << 3;
constexpr std::uint32_t kPatternSelectionItem = 1u << 4;
constexpr std::uint32_t kPatternExpandCollapse = 1u << 5;
constexpr std::uint32_t kUiaElementNotEnabled = 0x80040200u;
constexpr std::uint32_t kUiaElementNotAvailable = 0x80040201u;
constexpr std::uint32_t kUiaNotSupported = 0x80040204u;
constexpr std::uint32_t kUiaInvalidOperation = 0x80131509u;

[[noreturn]] void throw_uia(std::uint32_t code) {
    throw hresult_error(static_cast<hresult>(code));
}

std::shared_ptr<CanvasBridgeState> bridge_for(void* bridge_key) {
    auto it = g_bridges.find(bridge_key);
    return it == g_bridges.end() ? nullptr : it->second;
}

std::wstring copied_text(char16_t const* text, std::uint32_t length) {
    return std::wstring(reinterpret_cast<wchar_t const*>(text),
                        reinterpret_cast<wchar_t const*>(text + length));
}

AutomationControlType control_type(std::uint32_t role) {
    switch (role) {
        case 1: return AutomationControlType::Button;
        case 2: return AutomationControlType::Text;
        case 3: return AutomationControlType::Edit;
        case 5: return AutomationControlType::CheckBox;
        case 6: return AutomationControlType::RadioButton;
        case 7: return AutomationControlType::Button;
        case 8: return AutomationControlType::Slider;
        case 9: return AutomationControlType::ComboBox;
        case 11: return AutomationControlType::TabItem;
        case 12: return AutomationControlType::List;
        case 13: return AutomationControlType::ListItem;
        case 14: return AutomationControlType::Tab;
        default: return AutomationControlType::Group;
    }
}

bool diagnostics_enabled() {
    return std::getenv("ELWINDUI_WINUI3_DIAGNOSTICS") != nullptr;
}

void diagnostics_log(char const* format, ...) {
    if (!diagnostics_enabled()) {
        return;
    }
    char buffer[2048]{};
    va_list arguments;
    va_start(arguments, format);
    std::vsnprintf(buffer, sizeof(buffer), format, arguments);
    va_end(arguments);

    static std::mutex mutex;
    std::lock_guard lock(mutex);
    std::fputs(buffer, stderr);
    if (auto* path = std::getenv("ELWINDUI_WINUI3_DIAGNOSTICS_FILE"); path && *path) {
        std::ofstream file(path, std::ios::app);
        if (file) {
            file << buffer;
        }
    }
}

char const* pattern_name(PatternInterface const& pattern_interface) {
    switch (pattern_interface) {
        case PatternInterface::Invoke: return "Invoke";
        case PatternInterface::Toggle: return "Toggle";
        case PatternInterface::RangeValue: return "RangeValue";
        case PatternInterface::Value: return "Value";
        case PatternInterface::SelectionItem: return "SelectionItem";
        case PatternInterface::ExpandCollapse: return "ExpandCollapse";
        default: return "Unknown";
    }
}

// Appends the public children of `parent_id` in `bridge_key`'s host to `out`, parented to
// `parent`. A nested hosted tree spliced at a child position contributes its root's children in
// place (the nested root stays transparent); `depth` bounds nested-in-nested recursion.
void append_semantic_children(
    void* bridge_key,
    std::uint64_t parent_id,
    AutomationPeer const& parent,
    std::vector<AutomationPeer>& out,
    int depth);

}  // namespace

namespace winrt::Elwindui::WinUI3::Accessibility::implementation {

struct SemanticPeer : SemanticPeerT<SemanticPeer> {
    SemanticPeer(void* bridge_key, std::uint64_t id) : m_bridge_key(bridge_key), m_id(id) {}

    hstring GetClassNameCore() { return L"ElwindUI.Semantic"; }
    // SemanticPeer is intentionally virtual rather than backed by a XAML FrameworkElement. The
    // AutomationPeer base defaults both flags to false, which would make an otherwise valid
    // virtual peer disappear from UIA's control/content views. A stale peer must not remain
    // visible after its Core record is removed, so participation is queried on every call.
    bool IsControlElementCore() {
        ElwinduiAccessibilityNodeRecord record{};
        return TryGetCurrentRecord(record);
    }
    bool IsContentElementCore() {
        ElwinduiAccessibilityNodeRecord record{};
        return TryGetCurrentRecord(record);
    }

    hstring GetNameCore() {
        ElwinduiAccessibilityNodeRecord record{};
        if (!TryGetCurrentRecord(record)) {
            return {};
        }
        return hstring(copied_text(record.label, record.label_length));
    }

    AutomationControlType GetAutomationControlTypeCore() {
        ElwinduiAccessibilityNodeRecord record{};
        if (!TryGetCurrentRecord(record)) {
            return AutomationControlType::Group;
        }
        return control_type(record.role);
    }

    bool IsEnabledCore() {
        ElwinduiAccessibilityNodeRecord record{};
        return TryGetCurrentRecord(record) && (record.state_flags & kStateDisabled) == 0;
    }

    bool IsKeyboardFocusableCore() {
        ElwinduiAccessibilityNodeRecord record{};
        // Focusability is an advertised Core action, not the node's current focus state.
        return TryGetCurrentRecord(record) &&
               (record.actions_mask & (1u << kActionFocusCode)) != 0;
    }

    bool HasKeyboardFocusCore() {
        ElwinduiAccessibilityNodeRecord record{};
        // Checked-On is kStateCheckedOn (bit 2); only the focused state (bit 1) means focused.
        return TryGetCurrentRecord(record) && (record.state_flags & kStateFocused) != 0;
    }

    Windows::Foundation::Rect GetBoundingRectangleCore() {
        ElwinduiAccessibilityNodeRecord record{};
        if (!TryGetCurrentRecord(record)) {
            return {};
        }
        // WinUI composes virtual peers under their AutomationPeer parent and applies that
        // parent's screen origin after GetBoundingRectangleCore returns. Rust has already
        // converted the copied record to physical screen coordinates, so return the equivalent
        // parent-relative rect here; the framework then restores the measured parent origin.
        try {
            auto parent = GetParent();
            if (parent) {
                auto parent_bounds = parent.GetBoundingRectangle();
                return {
                    record.x - parent_bounds.X,
                    record.y - parent_bounds.Y,
                    record.width,
                    record.height,
                };
            }
        } catch (...) {
            // A late/stale parent must not turn a property read into a native exception. The
            // current record is still the best physical value available to this peer.
        }
        return {record.x, record.y, record.width, record.height};
    }

    hstring GetAutomationIdCore() {
        ElwinduiAccessibilityNodeRecord record{};
        if (!TryGetCurrentRecord(record)) {
            return {};
        }
        return hstring(copied_text(record.identifier, record.identifier_length));
    }

    Windows::Foundation::IInspectable GetPatternCore(PatternInterface const& pattern_interface) {
        ElwinduiAccessibilityNodeRecord record{};
        if (!TryGetCurrentRecord(record)) {
            diagnostics_log(
                "[elwindui-winui3][uia] GetPatternCore id=%llu pattern=%s record=missing "
                "patterns_mask=0x%08x requested_bit=0x%08x bit_present=0 "
                "returned=null provider_qi=not-tested\n",
                static_cast<unsigned long long>(m_id),
                pattern_name(pattern_interface),
                0u,
                pattern_bit(pattern_interface));
            return {};
        }
        const auto pattern = pattern_bit(pattern_interface);
        const bool bit_present = pattern != 0 && (record.patterns_mask & pattern) != 0;
        if (!bit_present) {
            diagnostics_log(
                "[elwindui-winui3][uia] GetPatternCore id=%llu pattern=%s record=present "
                "patterns_mask=0x%08x requested_bit=0x%08x bit_present=0 "
                "returned=null provider_qi=not-tested\n",
                static_cast<unsigned long long>(m_id),
                pattern_name(pattern_interface),
                record.patterns_mask,
                pattern);
            return {};
        }
        // Return the peer itself so the UIA bridge can query the provider interface implemented by
        // this semantic peer. This is the same object shape used by WinUI's custom-peer contract.
        auto result = get_strong().as<Windows::Foundation::IInspectable>();
        const bool provider_qi = try_provider_qi(result, pattern_interface);
        diagnostics_log(
            "[elwindui-winui3][uia] GetPatternCore id=%llu pattern=%s record=present "
            "patterns_mask=0x%08x requested_bit=0x%08x bit_present=1 "
            "returned=provider_object provider_qi=%s\n",
            static_cast<unsigned long long>(m_id),
            pattern_name(pattern_interface),
            record.patterns_mask,
            pattern,
            provider_qi ? "succeeded" : "failed");
        return result;
    }

    void SetFocusCore() {
        DispatchAction(0, kActionFocusCode);
    }

    // IInvokeProvider
    void Invoke() {
        diagnostics_log(
            "[elwindui-winui3][uia] SemanticPeer::Invoke id=%llu\n",
            static_cast<unsigned long long>(m_id));
        DispatchAction(kPatternInvoke, kActionActivateCode);
    }

    // IToggleProvider
    XamlAutomation::ToggleState ToggleState() {
        const auto record = CurrentRecordForPattern(kPatternToggle);
        if ((record.state_flags & kStateCheckedMixed) != 0) {
            return XamlAutomation::ToggleState::Indeterminate;
        }
        return (record.state_flags & kStateCheckedOn) != 0 ? XamlAutomation::ToggleState::On
                                                            : XamlAutomation::ToggleState::Off;
    }

    void Toggle() {
        DispatchAction(kPatternToggle, kActionActivateCode);
    }

    // IRangeValueProvider and IValueProvider both expose a Value() method with different return
    // types. The generated C++/WinRT ABI converts this single role-dependent result to the type
    // required by the interface that invoked it.
    struct ValueResult {
        double numeric{};
        hstring text{};

        operator double() const { return numeric; }
        operator hstring() const { return text; }
    };

    // IRangeValueProvider
    bool IsReadOnly() {
        return (CurrentValueRecord().state_flags & kStateReadOnly) != 0;
    }

    double LargeChange() {
        CurrentRecordForPattern(kPatternRangeValue);
        return std::numeric_limits<double>::quiet_NaN();
    }

    double Maximum() {
        return CurrentRecordForPattern(kPatternRangeValue).maximum;
    }

    double Minimum() {
        return CurrentRecordForPattern(kPatternRangeValue).minimum;
    }

    double SmallChange() {
        return CurrentRecordForPattern(kPatternRangeValue).step;
    }

    ValueResult Value() {
        const auto record = CurrentValueRecord();
        return ValueResult{record.value, hstring(copied_text(record.value_text, record.value_length))};
    }

    void SetValue(double value) {
        DispatchAction(kPatternRangeValue, kActionSetValueCode, value);
    }

    // IValueProvider
    void SetValue(hstring const& value) {
        DispatchTextAction(kPatternValue, kActionSetTextCode, value);
    }

    // ISelectionItemProvider
    bool IsSelected() {
        return (CurrentRecordForPattern(kPatternSelectionItem).state_flags & kStateSelected) != 0;
    }

    XamlProvider::IRawElementProviderSimple SelectionContainer() {
        CurrentRecordForPattern(kPatternSelectionItem);
        return nullptr;
    }

    void AddToSelection() {
        DispatchAction(kPatternSelectionItem, kActionSelectCode);
    }

    void RemoveFromSelection() {
        const auto record = CurrentRecordForPattern(kPatternSelectionItem);
        if ((record.state_flags & kStateDisabled) != 0) {
            throw_uia(kUiaElementNotEnabled);
        }
        throw_uia(kUiaInvalidOperation);
    }

    void Select() {
        DispatchAction(kPatternSelectionItem, kActionSelectCode);
    }

    // IExpandCollapseProvider
    XamlAutomation::ExpandCollapseState ExpandCollapseState() {
        return CurrentRecordForPattern(kPatternExpandCollapse).state_flags & (1u << 3)
                   ? XamlAutomation::ExpandCollapseState::Expanded
                   : XamlAutomation::ExpandCollapseState::Collapsed;
    }

    void Collapse() {
        DispatchAction(kPatternExpandCollapse, kActionCollapseCode);
    }

    void Expand() {
        DispatchAction(kPatternExpandCollapse, kActionExpandCode);
    }

    Windows::Foundation::Collections::IVector<
        winrt::Microsoft::UI::Xaml::Automation::Peers::AutomationPeer>
    GetChildrenCore() {
        std::vector<winrt::Microsoft::UI::Xaml::Automation::Peers::AutomationPeer> children;
        auto parent = get_strong().as<winrt::Microsoft::UI::Xaml::Automation::Peers::AutomationPeer>();
        append_semantic_children(m_bridge_key, m_id, parent, children, 0);
        return single_threaded_vector<
            winrt::Microsoft::UI::Xaml::Automation::Peers::AutomationPeer>(std::move(children));
    }

private:
    static bool try_provider_qi(
        Windows::Foundation::IInspectable const& object,
        PatternInterface const& pattern_interface) {
        try {
            switch (pattern_interface) {
                case PatternInterface::Invoke:
                    return object.try_as<XamlProvider::IInvokeProvider>() != nullptr;
                case PatternInterface::Toggle:
                    return object.try_as<XamlProvider::IToggleProvider>() != nullptr;
                case PatternInterface::RangeValue:
                    return object.try_as<XamlProvider::IRangeValueProvider>() != nullptr;
                case PatternInterface::Value:
                    return object.try_as<XamlProvider::IValueProvider>() != nullptr;
                case PatternInterface::SelectionItem:
                    return object.try_as<XamlProvider::ISelectionItemProvider>() != nullptr;
                case PatternInterface::ExpandCollapse:
                    return object.try_as<XamlProvider::IExpandCollapseProvider>() != nullptr;
                default: return false;
            }
        } catch (...) {
            return false;
        }
    }

    static std::uint32_t pattern_bit(PatternInterface const& pattern_interface) {
        switch (pattern_interface) {
            case PatternInterface::Invoke: return kPatternInvoke;
            case PatternInterface::Toggle: return kPatternToggle;
            case PatternInterface::RangeValue: return kPatternRangeValue;
            case PatternInterface::Value: return kPatternValue;
            case PatternInterface::SelectionItem: return kPatternSelectionItem;
            case PatternInterface::ExpandCollapse: return kPatternExpandCollapse;
            default: return 0;
        }
    }

    bool TryGetCurrentRecord(ElwinduiAccessibilityNodeRecord& record) {
        auto bridge = bridge_for(m_bridge_key);
        return bridge && bridge->callbacks.get_node &&
               bridge->callbacks.get_node(bridge->callbacks.context, m_id, &record);
    }

    ElwinduiAccessibilityNodeRecord CurrentRecordForPattern(std::uint32_t pattern) {
        ElwinduiAccessibilityNodeRecord record{};
        if (!TryGetCurrentRecord(record)) {
            throw_uia(kUiaElementNotAvailable);
        }
        if (pattern != 0 && (record.patterns_mask & pattern) == 0) {
            throw_uia(kUiaNotSupported);
        }
        return record;
    }

    ElwinduiAccessibilityNodeRecord CurrentValueRecord() {
        const auto record = CurrentRecordForPattern(0);
        if ((record.patterns_mask & (kPatternRangeValue | kPatternValue)) == 0) {
            throw_uia(kUiaNotSupported);
        }
        return record;
    }

    struct ActionDispatch {
        void* context{};
        decltype(ElwinduiAccessibilityCallbacks::dispatch_action) callback{};
    };

    ActionDispatch ActionFor(std::uint32_t pattern, std::uint32_t action_code) {
        ActionDispatch action{};
        {
            const auto record = CurrentRecordForPattern(pattern);
            if ((record.state_flags & kStateDisabled) != 0) {
                throw_uia(kUiaElementNotEnabled);
            }
            if ((record.actions_mask & (1u << action_code)) == 0) {
                throw_uia(kUiaNotSupported);
            }
            auto bridge = bridge_for(m_bridge_key);
            if (!bridge || !bridge->callbacks.dispatch_action) {
                throw_uia(kUiaInvalidOperation);
            }
            action.context = bridge->callbacks.context;
            action.callback = bridge->callbacks.dispatch_action;
        }
        return action;
    }

    void DispatchAction(
        std::uint32_t pattern,
        std::uint32_t action_code,
        double numeric_value = 0.0) {
        const auto action = ActionFor(pattern, action_code);
        const auto dispatched = action.callback(action.context, m_id, action_code, numeric_value, nullptr, 0);
        diagnostics_log(
            "[elwindui-winui3][uia] Core dispatch id=%llu action_code=%u result=%u\n",
            static_cast<unsigned long long>(m_id),
            action_code,
            dispatched);
        if (dispatched == 0) {
            throw_uia(kUiaInvalidOperation);
        }
    }

    void DispatchTextAction(
        std::uint32_t pattern,
        std::uint32_t action_code,
        hstring const& value) {
        const auto action = ActionFor(pattern, action_code);
        const auto* text = reinterpret_cast<char16_t const*>(value.c_str());
        const auto dispatched = action.callback(
                action.context,
                m_id,
                action_code,
                0.0,
                text,
                static_cast<std::uint32_t>(value.size()));
        diagnostics_log(
            "[elwindui-winui3][uia] Core dispatch id=%llu action_code=%u result=%u\n",
            static_cast<unsigned long long>(m_id),
            action_code,
            dispatched);
        if (dispatched == 0) {
            throw_uia(kUiaInvalidOperation);
        }
    }

    void* m_bridge_key;
    std::uint64_t m_id;
};

}  // namespace winrt::Elwindui::WinUI3::Accessibility::implementation

namespace {

using SemanticPeer = winrt::Elwindui::WinUI3::Accessibility::implementation::SemanticPeer;

// Deep enough for any realistic TabView/ScrollView nesting; it only stops a malformed cycle.
constexpr int kMaxNestedHostDepth = 32;

void append_semantic_children(
    void* bridge_key,
    std::uint64_t parent_id,
    AutomationPeer const& parent,
    std::vector<AutomationPeer>& out,
    int depth) {
    auto bridge = bridge_for(bridge_key);
    if (!bridge || !bridge->callbacks.child_count || !bridge->callbacks.child_id ||
        depth > kMaxNestedHostDepth) {
        return;
    }
    auto const& callbacks = bridge->callbacks;
    auto count = callbacks.child_count(callbacks.context, parent_id);
    for (std::uint32_t index = 0; index < count; ++index) {
        if (callbacks.child_bridge) {
            if (auto nested = callbacks.child_bridge(callbacks.context, parent_id, index)) {
                if (nested != bridge_key) {
                    append_semantic_children(nested, 0, parent, out, depth + 1);
                }
                continue;
            }
        }
        auto child = callbacks.child_id(callbacks.context, parent_id, index);
        if (child == 0) continue;
        auto it = bridge->peers.find(child);
        if (it == bridge->peers.end()) {
            it = bridge->peers.emplace(child, make<SemanticPeer>(bridge_key, child)).first;
        }
        // Virtual peers have no visual owner from which WinUI can infer this relationship, and a
        // spliced nested peer's public parent is the node it is spliced under.
        it->second.SetParent(parent);
        out.push_back(it->second);
    }
}

struct SemanticRootPeer : FrameworkElementAutomationPeerT<SemanticRootPeer> {
    SemanticRootPeer(FrameworkElement const& owner, void* bridge_key)
        : FrameworkElementAutomationPeerT<SemanticRootPeer>(owner), m_bridge_key(bridge_key) {}

    hstring GetClassNameCore() { return L"ElwindUI.SemanticRoot"; }
    hstring GetNameCore() { return {}; }
    AutomationControlType GetAutomationControlTypeCore() { return AutomationControlType::Group; }

    Windows::Foundation::Rect GetBoundingRectangleCore() {
        ElwinduiAccessibilityNodeRecord record{};
        auto bridge = bridge_for(m_bridge_key);
        if (bridge && bridge->callbacks.get_node &&
            bridge->callbacks.get_node(bridge->callbacks.context, 0, &record) != 0) {
            return {record.x, record.y, record.width, record.height};
        }
        return {};
    }

    Windows::Foundation::Collections::IVector<AutomationPeer> GetChildrenCore() {
        std::vector<AutomationPeer> children;
        // Keep the virtual peer graph connected even though semantic nodes are not native XAML
        // children; active nested hosts are spliced in at their owners' positions.
        append_semantic_children(m_bridge_key, 0, get_strong().as<AutomationPeer>(), children, 0);
        return single_threaded_vector<AutomationPeer>(std::move(children));
    }

private:
    void* m_bridge_key;
};

struct AccessibilityCanvas : CanvasT<AccessibilityCanvas> {
    AutomationPeer OnCreateAutomationPeer() {
        auto inspectable = get_strong().as<Windows::Foundation::IInspectable>();
        auto key = get_abi(inspectable);
        auto peer = make<SemanticRootPeer>(*this, key);
        if (auto bridge = bridge_for(key)) {
            bridge->root_peer = peer;
        }
        return peer;
    }
};

}  // namespace

extern "C" __declspec(dllexport) void* elwindui_winui3_accessibility_canvas_create() {
    try {
        auto canvas = make<AccessibilityCanvas>();
        auto inspectable = canvas.as<Windows::Foundation::IInspectable>();
        auto key = get_abi(inspectable);
        g_bridges.emplace(key, std::make_shared<CanvasBridgeState>());
        return detach_abi(inspectable);
    } catch (...) {
        return nullptr;
    }
}

extern "C" __declspec(dllexport) std::uint32_t elwindui_winui3_accessibility_canvas_set_callbacks(
    void* bridge_key,
    ElwinduiAccessibilityCallbacks const* callbacks) {
    auto bridge = bridge_for(bridge_key);
    if (!bridge) return 0;
    bridge->callbacks = callbacks ? *callbacks : ElwinduiAccessibilityCallbacks{};
    return 1;
}

extern "C" __declspec(dllexport) void elwindui_winui3_accessibility_canvas_refresh(
    void* bridge_key,
    std::uint32_t structure_changed) {
    auto bridge = bridge_for(bridge_key);
    if (!bridge || !bridge->root_peer) return;
    try {
        // Every effective snapshot change may invalidate cached property values. Only an actual
        // semantic topology change is announced as a structure mutation.
        bridge->root_peer->InvalidatePeer();
        if (structure_changed != 0) {
            bridge->root_peer->RaiseStructureChangedEvent(
                AutomationStructureChangeType::ChildrenInvalidated, nullptr);
        }
    } catch (...) {
        // Refresh is best effort and must never affect the render/input path.
    }
}

extern "C" __declspec(dllexport) void elwindui_winui3_accessibility_canvas_detach(void* bridge_key) {
    g_bridges.erase(bridge_key);
}
