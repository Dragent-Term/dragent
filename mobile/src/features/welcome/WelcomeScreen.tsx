import { useRef, useState, type ComponentRef } from "react";
import { ScrollView, StyleSheet, useWindowDimensions, View, type NativeScrollEvent, type NativeSyntheticEvent } from "react-native";
import { router } from "expo-router";
import { useSafeAreaInsets } from "react-native-safe-area-context";
import AsyncStorage from "@react-native-async-storage/async-storage";
import { useLingui } from "@lingui/react";
import { AppText, Button, DragentMark, Icon, type IconName } from "../../components";
import { useTheme } from "../../theme";
import { radii, spacing } from "../../theme/tokens";

export const WELCOME_SEEN_KEY = "dragent.welcome.seen.v1";

interface Page {
  readonly titleId: string;
  readonly titleDefault: string;
  readonly leadId: string;
  readonly leadDefault: string;
  readonly points: readonly { icon: IconName; id: string; defaultText: string }[];
}

const PAGES: readonly Page[] = [
  {
    titleId: "welcome.p1.title",
    titleDefault: "Your agents, wherever you are",
    leadId: "welcome.p1.lead",
    leadDefault: "Dragent on your phone follows the agents working on your desktop.",
    points: [
      { icon: "agent", id: "welcome.p1.a", defaultText: "See every agent and what it's doing, in chat or terminal." },
      { icon: "message", id: "welcome.p1.b", defaultText: "Answer them, approve what they ask, and start new work." },
      { icon: "bell", id: "welcome.p1.c", defaultText: "Get told the moment one needs you or finishes." },
    ],
  },
  {
    titleId: "welcome.p2.title",
    titleDefault: "Pair with your desktop",
    leadId: "welcome.p2.lead",
    leadDefault: "Your phone connects to the Dragent app on your computer.",
    points: [
      { icon: "monitor", id: "welcome.p2.a", defaultText: "Open Dragent on your computer." },
      { icon: "settings", id: "welcome.p2.b", defaultText: "Go to Settings → Mobile and choose Show QR code." },
      { icon: "scan", id: "welcome.p2.c", defaultText: "Scan it here. That's it." },
    ],
  },
  {
    titleId: "welcome.p3.title",
    titleDefault: "Private by design",
    leadId: "welcome.p3.lead",
    leadDefault: "What passes between your phone and your desktop is end-to-end encrypted.",
    points: [
      { icon: "shield", id: "welcome.p3.a", defaultText: "Our server only passes it along. It can't read it." },
      { icon: "monitor", id: "welcome.p3.b", defaultText: "Your code and keys stay on your own machines." },
      { icon: "close", id: "welcome.p3.c", defaultText: "Unpair a phone from either side at any time." },
    ],
  },
];

/** Shown once, before the first pairing: what the app does, how to pair, and that it's private. */
export function WelcomeScreen() {
  const { theme } = useTheme();
  const { i18n } = useLingui();
  const insets = useSafeAreaInsets();
  const { width } = useWindowDimensions();
  const pager = useRef<ComponentRef<typeof ScrollView>>(null);
  const [page, setPage] = useState(0);
  const last = page === PAGES.length - 1;

  const finish = (scan: boolean) => {
    void AsyncStorage.setItem(WELCOME_SEEN_KEY, "1").catch(() => {});
    if (scan) router.replace("/pair-scan");
    else router.replace("/");
  };
  const goTo = (index: number) => {
    setPage(index);
    pager.current?.scrollTo({ x: index * width, animated: true });
  };
  const onScrollEnd = (event: NativeSyntheticEvent<NativeScrollEvent>) => {
    setPage(Math.round(event.nativeEvent.contentOffset.x / Math.max(1, width)));
  };

  return (
    <View style={[styles.frame, { backgroundColor: theme.colors.background, paddingTop: insets.top, paddingBottom: insets.bottom + spacing.md }]}>
      <View style={styles.topBar}>
        {!last ? <Button label={i18n._({ id: "welcome.skip", message: "Skip" })} size="sm" variant="ghost" onPress={() => goTo(PAGES.length - 1)} /> : <View />}
      </View>
      <ScrollView
        ref={pager}
        horizontal
        pagingEnabled
        showsHorizontalScrollIndicator={false}
        onMomentumScrollEnd={onScrollEnd}
        style={styles.pager}
      >
        {PAGES.map((entry, index) => (
          <View key={entry.titleId} style={[styles.page, { width }]}>
            <View style={[styles.hero, { backgroundColor: theme.colors.surfaceRaised, borderColor: theme.colors.border }]}>
              {index === 0 ? <DragentMark size={56} /> : <Icon name={index === 1 ? "scan" : "shield"} size={40} tone="accent" />}
            </View>
            <AppText style={styles.title}>{i18n._({ id: entry.titleId, message: entry.titleDefault })}</AppText>
            <AppText tone="textMuted" style={styles.lead}>{i18n._({ id: entry.leadId, message: entry.leadDefault })}</AppText>
            <View style={styles.points}>
              {entry.points.map((point, step) => (
                <View key={point.id} style={styles.point}>
                  <View style={[styles.pointIcon, { backgroundColor: theme.colors.surfaceRaised }]}>
                    {index === 1 ? (
                      <AppText style={[styles.step, { color: theme.colors.accent }]}>{step + 1}</AppText>
                    ) : (
                      <Icon name={point.icon} size={16} tone="text" />
                    )}
                  </View>
                  <AppText style={styles.pointText}>{i18n._({ id: point.id, message: point.defaultText })}</AppText>
                </View>
              ))}
            </View>
          </View>
        ))}
      </ScrollView>
      <View style={styles.dots} accessibilityLabel={i18n._({ id: "welcome.page-counter", message: "Page {current} of {total}", values: { current: page + 1, total: PAGES.length } })}>
        {PAGES.map((entry, index) => (
          <View key={entry.titleId} style={[styles.dot, { backgroundColor: index === page ? theme.colors.accent : theme.colors.border, width: index === page ? 18 : 6 }]} />
        ))}
      </View>
      <View style={styles.actions}>
        {last ? (
          <>
            <Button label={i18n._({ id: "welcome.scan-qr", message: "Scan the QR code" })} onPress={() => finish(true)} />
            <Button label={i18n._({ id: "welcome.not-now", message: "Not now" })} variant="ghost" onPress={() => finish(false)} />
          </>
        ) : (
          <Button label={i18n._({ id: "welcome.next", message: "Next" })} onPress={() => goTo(page + 1)} />
        )}
      </View>
    </View>
  );
}

const styles = StyleSheet.create({
  frame: { flex: 1 },
  topBar: { flexDirection: "row", justifyContent: "flex-end", paddingHorizontal: spacing.md, minHeight: 44, alignItems: "center" },
  pager: { flex: 1 },
  page: { paddingHorizontal: spacing.xl, justifyContent: "center", gap: spacing.md },
  hero: { alignSelf: "center", width: 96, height: 96, borderRadius: 28, borderCurve: "continuous", borderWidth: StyleSheet.hairlineWidth, alignItems: "center", justifyContent: "center", marginBottom: spacing.sm },
  title: { fontSize: 26, lineHeight: 32, fontWeight: "700", textAlign: "center", letterSpacing: -0.4 },
  lead: { fontSize: 16, lineHeight: 22, textAlign: "center" },
  points: { gap: spacing.md, marginTop: spacing.md },
  point: { flexDirection: "row", alignItems: "center", gap: spacing.sm },
  pointIcon: { width: 36, height: 36, borderRadius: radii.md, alignItems: "center", justifyContent: "center" },
  step: { fontWeight: "700", fontSize: 15 },
  pointText: { flex: 1, minWidth: 0, fontSize: 15, lineHeight: 21 },
  dots: { flexDirection: "row", justifyContent: "center", gap: 6, paddingVertical: spacing.md },
  dot: { height: 6, borderRadius: 3 },
  actions: { paddingHorizontal: spacing.lg, gap: spacing.xs },
});
