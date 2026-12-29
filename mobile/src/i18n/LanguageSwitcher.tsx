/**
 * LanguageSwitcher — select-input + dropdown modal, built from scratch.
 *
 * No Picker / third-party select dep: a pressable select field showing the
 * effective language opens an RN `Modal` dropdown sheet with every option in
 * its own language (never translated, never flags). Selecting persists
 * (AsyncStorage, same BCP-47 domain) via the provider and re-renders;
 * controlled `value` skips the provider write and just notifies `onChange`.
 * No full reload needed on native.
 */
import { useCallback, useState } from "react";
import {
  FlatList,
  Modal,
  Pressable,
  StyleSheet,
  View,
} from "react-native";
import { AppText, Control } from "../components";
import { useTheme } from "../theme";
import {
  LOCALE_LABELS,
  SUPPORTED_LOCALES,
  type SupportedLocale,
} from "./locales";
import { useI18nLocale, useSetLocale } from "./provider";

export function LanguageSwitcher({
  value,
  onChange,
  label = "Language",
}: {
  /** Controlled locale; omitted → uses the provider locale. */
  value?: SupportedLocale | undefined;
  /** Called after persist+activate; omitted → provider setLocale only. */
  onChange?: ((next: SupportedLocale) => void) | undefined;
  /** Accessible label for the select field. */
  label?: string | undefined;
}): React.JSX.Element {
  const { theme } = useTheme();
  const providerLocale = useI18nLocale();
  const setProviderLocale = useSetLocale();
  const current = value ?? providerLocale;
  const [open, setOpen] = useState(false);

  const close = useCallback(() => setOpen(false), []);
  const openMenu = useCallback(() => setOpen(true), []);

  const pick = useCallback(
    (next: SupportedLocale) => {
      void (async () => {
        setOpen(false);
        if (next === current) {
          onChange?.(next);
          return;
        }
        if (value === undefined) await setProviderLocale(next);
        onChange?.(next);
      })();
    },
    [current, onChange, setProviderLocale, value],
  );

  return (
    <View>
      <Control
        accessibilityRole="combobox"
        accessibilityLabel={label}
        accessibilityState={{ expanded: open }}
        accessibilityHint={`Current language: ${LOCALE_LABELS[current]}. Activates a language picker dialog.`}
        onPress={openMenu}
        style={({ pressed, hovered }) => [
          styles.field,
          {
            borderColor: theme.colors.border,
            backgroundColor:
              pressed || hovered
                ? theme.colors.surfaceRaised
                : theme.colors.surface,
          },
        ]}
      >
        <AppText variant="body" numberOfLines={1} style={styles.fieldLabel}>
          {LOCALE_LABELS[current]}
        </AppText>
        <AppText
          variant="body"
          aria-hidden
          style={[styles.chevron, open && styles.chevronOpen]}
        >
          ▾
        </AppText>
      </Control>

      <Modal
        visible={open}
        transparent
        animationType="fade"
        statusBarTranslucent
        onRequestClose={close}
        accessibilityViewIsModal
      >
        <Pressable
          accessibilityRole="button"
          accessibilityLabel={`Close ${label} dialog`}
          onPress={close}
          style={[styles.backdrop, { backgroundColor: "rgba(0,0,0,0.45)" }]}
        >
          <Pressable
            accessibilityRole="listbox"
            accessibilityLabel={label}
            onPress={() => {}}
            style={[
              styles.sheet,
              {
                backgroundColor: theme.colors.surface,
                borderColor: theme.colors.border,
              },
            ]}
          >
            <AppText variant="title" style={styles.sheetTitle}>
              {label}
            </AppText>
            <FlatList
              data={SUPPORTED_LOCALES}
              keyExtractor={(locale) => locale}
              renderItem={({ item: locale }) => {
                const selected = locale === current;
                return (
                  <Control
                    key={locale}
                    accessibilityRole="option"
                    accessibilityState={{ selected }}
                    accessibilityLabel={`${LOCALE_LABELS[locale]}${selected ? ", selected" : ""}`}
                    onPress={() => pick(locale)}
                    style={({ pressed, hovered }) => [
                      styles.option,
                      {
                        backgroundColor:
                          pressed || hovered
                            ? theme.colors.surfaceRaised
                            : "transparent",
                      },
                    ]}
                  >
                    <AppText
                      variant="body"
                      style={selected ? styles.selected : undefined}
                    >
                      {LOCALE_LABELS[locale]}
                    </AppText>
                    {selected ? (
                      <AppText
                        variant="body"
                        aria-hidden
                        style={{ color: theme.colors.accent }}
                      >
                        ✓
                      </AppText>
                    ) : null}
                  </Control>
                );
              }}
              ItemSeparatorComponent={() => (
                <View
                  style={[
                    styles.separator,
                    { backgroundColor: theme.colors.border },
                  ]}
                />
              )}
              style={styles.list}
            />
            <Control
              accessibilityRole="button"
              accessibilityLabel="Close"
              onPress={close}
              style={({ pressed, hovered }) => [
                styles.cancel,
                {
                  borderColor: theme.colors.border,
                  backgroundColor:
                    pressed || hovered
                      ? theme.colors.surfaceRaised
                      : "transparent",
                },
              ]}
            >
              <AppText variant="body">Close</AppText>
            </Control>
          </Pressable>
        </Pressable>
      </Modal>
    </View>
  );
}

const styles = StyleSheet.create({
  field: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingHorizontal: 14,
    paddingVertical: 12,
    borderRadius: 9,
    borderWidth: 1,
    gap: 12,
  },
  fieldLabel: { flex: 1 },
  chevron: { fontSize: 16, lineHeight: 20 },
  chevronOpen: { transform: [{ rotate: "180deg" }] },
  backdrop: {
    flex: 1,
    justifyContent: "flex-end",
  },
  sheet: {
    maxHeight: "75%",
    borderTopLeftRadius: 16,
    borderTopRightRadius: 16,
    borderWidth: 1,
    borderBottomWidth: 0,
    paddingHorizontal: 8,
    paddingTop: 12,
    paddingBottom: 16,
  },
  sheetTitle: { paddingHorizontal: 12, paddingBottom: 8 },
  list: { flexGrow: 0 },
  option: {
    flexDirection: "row",
    alignItems: "center",
    justifyContent: "space-between",
    paddingHorizontal: 12,
    paddingVertical: 12,
    borderRadius: 8,
  },
  selected: { fontWeight: "600" },
  separator: { height: StyleSheet.hairlineWidth, marginHorizontal: 12 },
  cancel: {
    alignItems: "center",
    paddingVertical: 12,
    borderRadius: 8,
    borderWidth: 1,
    marginTop: 8,
    marginHorizontal: 4,
  },
});
