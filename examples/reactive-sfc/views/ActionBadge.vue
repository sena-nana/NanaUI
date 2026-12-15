<script setup lang="rust">
defineProps!(
    label: String,
    #[prop(default = String::from("ok"))] detail: String,
    on_trigger: impl Fn() + Send + 'static,
);
</script>

<template>
  <Row gap="8px" padding="4px">
    <Text key="label">{{ label }}</Text>
    <Text key="detail">{{ detail }}</Text>
    <Button key="trigger" @activate="on_trigger">触发</Button>
  </Row>
</template>
